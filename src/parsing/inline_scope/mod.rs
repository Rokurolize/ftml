use crate::tree::{
    Alignment, AnchorTarget, AttributeMap, Bibliography, BibliographyList,
    BibliographyScopeWrapper, ColorElement, Container, ContainerType, Element, Heading,
    HeadingReopen, InlineFormatKind, LinkLabel, LinkLocation, LinkType, ListItem, Module,
    PartialElement, TabViewItem, TableType, WIKIDOT_BLOCK_CHUNK_PREFIX_MARKER,
    WIKIDOT_CENTER_MONO_LEADING_SPACE_MARKER,
    WIKIDOT_CENTERED_DIV_CLOSE_PARAGRAPH_MARKER, WIKIDOT_CENTERED_RUN_PARAGRAPH_MARKER,
    WIKIDOT_CONTROL_ONLY_PARAGRAPH_MARKER, WIKIDOT_DEFINITION_TERM_NESTED_SPAN_MARKER,
    WIKIDOT_EMPTY_FOOTNOTE_TAIL_BARE_MARKER, WIKIDOT_FORMAT_LABEL_INSIDE_LIST_MARKER,
    WIKIDOT_FORMAT_LABEL_LIST_CLOSE_TAIL_BARE_MARKER,
    WIKIDOT_FORMAT_LABEL_LIST_CLOSE_TAIL_BREAK_MARKER,
    WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER, WIKIDOT_HEADING_REOPEN_MARKER,
    WIKIDOT_HTML_LINE_BOUNDARY_MARKER, WIKIDOT_LIST_ITEM_BLANK_LINE_MARKER,
    WIKIDOT_LIST_POST_BLANK_GAP_MARKER, WIKIDOT_POST_LIST_BLANK_GAP_MARKER,
    WIKIDOT_QUOTE_BLANK_ANCHOR_MARKER, WIKIDOT_QUOTE_EMPTY_EXPLICIT_LIST_MARKER,
    WIKIDOT_SPAN_BORROWS_CLOSER_MARKER, WIKIDOT_SPAN_LIST_CLOSE_TAIL_BARE_MARKER,
    WIKIDOT_SPAN_LIST_CLOSE_TAIL_BLANK_MARKER, WIKIDOT_SPAN_LIST_CLOSE_TAIL_BREAK_MARKER,
    WIKIDOT_SPAN_LIST_CLOSE_TAIL_FOLD_MARKER, WIKIDOT_SPAN_LIST_CLOSE_TAIL_LEAD_MARKER,
    WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BARE_MARKER,
    WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BLANK_MARKER,
    WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BREAK_MARKER,
    WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_FOLD_MARKER,
    WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_LEAD_MARKER, WIKIDOT_WS_MONO_VANISH_MARKER,
    WikidotBlockCloseKind, WikidotBlockShell, WikidotFrameLink, WikidotInternalFlags,
    WikidotTrailingRawShape,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::mem;

mod anchor_scope;
mod format_scope;
mod foster;
mod markers;
#[cfg(test)]
mod tests;

use self::anchor_scope::*;
pub(crate) use self::format_scope::literalises_around_explicit_list;
use self::format_scope::*;
use self::foster::*;
use self::markers::*;
pub(crate) use self::markers::{
    SpanListCloseTail, TREE_FEAT_ANCHOR_OPEN, TREE_FEAT_BLOCKQUOTE,
    TREE_FEAT_COLLAPSIBLE, TREE_FEAT_CROSSED_TAIL, TREE_FEAT_EXPLICIT_LIST,
    TREE_FEAT_FOSTER, TREE_FEAT_HEADER, TREE_FEAT_LIST, TREE_FEAT_LITERAL_TEXT,
    TREE_FEAT_SPAN, WIKIDOT_SCORE_BARE_AFTER_BLOCK_ATTRIBUTE, format_open_marker,
    strip_list_item_blank_line_markers, strip_post_list_blank_gap_markers,
    strip_wikidot_list_markers,
};
pub(super) use self::markers::{
    WIKIDOT_LITERAL_NESTED_ANCHOR_ATTRIBUTE,
    WIKIDOT_SCORE_ANCHOR_AFTER_ANCHOR_BLANK_ATTRIBUTE,
    WIKIDOT_SCORE_ANCHOR_AFTER_ANCHOR_BREAK_ATTRIBUTE,
    WIKIDOT_SCORE_ANCHOR_AFTER_LIST_ATTRIBUTE, WIKIDOT_SCORE_ANCHOR_ATTRIBUTE,
    WIKIDOT_SCORE_ANCHOR_UNWRAPPED_ATTRIBUTE, WIKIDOT_SCORE_KEEP_CLOSING_BREAK_ATTRIBUTE,
    WIKIDOT_SCORE_KEEP_PRECEDING_BREAK_ATTRIBUTE,
    WIKIDOT_SCORE_KEEP_TRAILING_BREAK_ATTRIBUTE, WIKIDOT_SCORE_SPAN_UNWRAPPED_ATTRIBUTE,
};

const MAX_ACTIVE_INLINE_SCOPES: usize = 101;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScopeKind {
    Size,
    Span,
    Format(InlineFormatKind),
    Color,
    Anchor,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InlineTag {
    Span,
    Strong,
    Emphasis,
    Monospace,
    Subscript,
    Superscript,
    Anchor,
}

fn inline_tag_for_ctype(ctype: ContainerType) -> InlineTag {
    match ctype {
        ContainerType::Bold => InlineTag::Strong,
        ContainerType::Italics => InlineTag::Emphasis,
        ContainerType::Monospace => InlineTag::Monospace,
        ContainerType::Subscript => InlineTag::Subscript,
        ContainerType::Superscript => InlineTag::Superscript,
        _ => InlineTag::Span,
    }
}

#[derive(Clone)]
enum ScopeWrapper<'t> {
    Container {
        ctype: ContainerType,
        attributes: AttributeMap<'t>,
    },
    Color {
        color: Cow<'t, str>,
        background: bool,
    },
    Anchor {
        attributes: AttributeMap<'t>,
        target: Option<AnchorTarget>,
    },
}

impl<'t> ScopeWrapper<'t> {
    fn tag(&self) -> InlineTag {
        match self {
            ScopeWrapper::Container { ctype, .. } => inline_tag_for_ctype(*ctype),
            ScopeWrapper::Color { .. } => InlineTag::Span,
            ScopeWrapper::Anchor { .. } => InlineTag::Anchor,
        }
    }

    fn wrap(&self, elements: Vec<Element<'t>>) -> Element<'t> {
        match self {
            ScopeWrapper::Container { ctype, attributes } => Element::Container(
                Box::new(Container::new(*ctype, elements, attributes.clone())),
            ),
            ScopeWrapper::Color { color, background } => {
                Element::Color(Box::new(ColorElement {
                    color: color.clone(),
                    background: *background,
                    elements,
                    attributes: AttributeMap::new(),
                }))
            }
            ScopeWrapper::Anchor { attributes, target } => Element::Anchor {
                target: *target,
                attributes: attributes.clone(),
                elements: Box::new(elements),
            },
        }
    }
}

struct PendingScope {
    ordinal: usize,
    accepted: bool,
    scored: bool,
}

fn pending_block_closer_literal(output: &[Element<'_>], run: &[Element<'_>]) -> bool {
    let mut tail = String::new();
    let mut recent: Vec<&Element<'_>> = output.iter().rev().take(10).collect();
    recent.reverse();
    for element in recent {
        push_closer_probe(element, &mut tail);
    }
    for element in run {
        push_closer_probe(element, &mut tail);
    }
    ["[[/div]]", "[[/note]]", "[[/collapsible]]"]
        .iter()
        .any(|literal| tail.contains(literal))
}

fn push_closer_probe(element: &Element<'_>, tail: &mut String) {
    match element {
        Element::Text(text) => tail.push_str(text),
        Element::LineBreak | Element::LineBreaks(_) => tail.push('\n'),
        _ => tail.push('\u{0}'),
    }
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
enum ScopeMaterialization {
    #[default]
    LiveUnmaterialized,
    Pending,
    Materialized,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
struct ScopeLifecycle {
    state: ScopeMaterialization,
    ever_materialized: bool,
    afterlife: bool,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
struct ScopeContentState {
    has_content: bool,
    empty_first_child: bool,
}

/// Tracks whether a scope body forms a spaced empty-inline allocation
/// (refcorr351): a sequence of empty-inline units (empty raw pairs, empty
/// span/size scopes) with a whitespace separator between two units. Live
/// Wikidot keeps the outer span/size container for such a body even though
/// it renders empty, so a scope that reaches `Qualified` has its container
/// materialised with `RETAIN_EMPTY_SPAN` instead of being dropped.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
enum SpacedAllocState {
    #[default]
    Start,
    Unit,
    UnitSeparator,
    Qualified,
}

impl SpacedAllocState {
    fn note_unit(&mut self) {
        *self = match self {
            Self::Start => Self::Unit,
            Self::UnitSeparator => Self::Qualified,
            Self::Unit | Self::Qualified => *self,
        };
    }

    fn note_separator(&mut self) {
        if *self == Self::Unit {
            *self = Self::UnitSeparator;
        }
    }

    fn qualified(self) -> bool {
        self == Self::Qualified
    }
}

fn spaced_alloc_separator(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c == ' ' || c == '\t')
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
enum ScopeWrapSuppression {
    #[default]
    Inactive,
    BeforeOrdinal(usize),
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
struct HeadingState {
    wrapper: Option<usize>,
    wrapper_dying: bool,
    barrier_pended: bool,
    next_is_reopen_collapsible: bool,
    next_is_reopen_heading_image: bool,
    in_reopen_heading_image: bool,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
struct ListCloseCrossingState {
    last_list_ordinal: usize,
    post_list_crossed_close: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LooseLeadKind {
    Align,
    OtherBlock,
}

#[derive(Clone, Copy, Debug, Default)]
struct LooseScopeState {
    lead: Option<LooseLeadKind>,
    content_breaks_used: bool,
    had_inline_content: bool,
    had_horiz: bool,
    had_nested_block: bool,
    post_center_segment: bool,
    post_center_has_inline_content: bool,
}

struct ActiveScope<'t> {
    wrapper: ScopeWrapper<'t>,
    kind: ScopeKind,
    scored: bool,
    keep_closing_break: bool,
    keep_trailing_break: bool,
    definition_term_nested: bool,
    empty_raw_remaining_units: Option<usize>,
    content: ScopeContentState,
    spaced_alloc: SpacedAllocState,
    lifecycle: ScopeLifecycle,
    loose: LooseScopeState,
    block_balance0: usize,
    crossed_enclosing_block: bool,
    origin: usize,
    previous_active: Option<usize>,
    next_active: Option<usize>,
}

#[derive(Clone)]
enum IstEntry<'t> {
    Scope {
        tag: InlineTag,
        position: usize,
        kind: ScopeKind,
        wrapper: ScopeWrapper<'t>,
        scored: bool,
        origin: usize,
    },
    Inline {
        tag: InlineTag,
        wrapper: ScopeWrapper<'t>,
    },
}

impl<'t> IstEntry<'t> {
    fn tag(&self) -> InlineTag {
        match self {
            IstEntry::Scope { tag, .. } => *tag,
            IstEntry::Inline { tag, .. } => *tag,
        }
    }
}

#[derive(Default)]
struct ActiveScopes<'t> {
    scopes: Vec<ActiveScope<'t>>,
    active_tail: Option<usize>,
    watches: Vec<(usize, Vec<InlineTag>)>,
    leading_space_moves_out: bool,
    close_pairs: BTreeMap<usize, usize>,
    open_instances: BTreeMap<usize, usize>,
    istack: Vec<IstEntry<'t>>,
    cell_local: bool,
    heading: HeadingState,
    /// When a heading barrier's post-closer tail is lowered with
    /// `wrap_suppression`, only scopes opened before the tail stay bare (the
    /// heading wrapper and label scopes crossing the barrier); a span opened
    /// and closed inside the tail materialises normally
    /// (cnl3-color-user-span-same-line keeps `<span>z</span>` in the label).
    /// `All` suppresses every scope (heading reopen path).
    wrap_suppression: ScopeWrapSuppression,
    /// Ordinal watermark of the last explicit list element emitted into the
    /// current sequence's output (B2 anchor-close-inside dissolve, item 82
    /// residual): an anchor close whose scope ordinal precedes this is a close
    /// of a scope that crossed the list.
    list_crossing: ListCloseCrossingState,
    /// Positions of the span/size scopes that were active when a frame
    /// element's children lowering began (d8-44). While set, a tabview
    /// adjacent to a frame edge or another block inside those children
    /// keeps the entering-scope segment live renders (as `<span> </span>`
    /// or `<span><br></span>`); scopes opened inside the children do not
    /// take this path.
    frame_entry: Option<Vec<usize>>,
    drop_empty_inline_owner_paragraph: bool,
    breaks_after_bare_lead_list: Option<usize>,
    bare_lead_into_final_list: bool,
    format_crosses_explicit_list: bool,
    hoist_trailing_space_at_end: bool,
    hoisted_trailing_space_out: bool,
    preserved_trailing_space_in_inline: bool,
    nested_scored_anchor_closers: usize,
    nested_scored_span_closers: usize,
    nested_scored_inner_anchor_closers: usize,
    nested_unscored_anchor_closers: usize,
    istack_unlinked_unscored_anchor_closers: usize,
    nested_scored_anchor_crossed_block: bool,
    killed_scored_anchor_closers: usize,
    in_blockquote_children: bool,
    early_closed_size_closers: usize,
    scored_anchor_after_list_position: Option<usize>,
    pending_loose_lead: Option<LooseLeadKind>,
    enclosing_block_depth: usize,
    /// Depth of explicit-list item bodies whose direct children sequence
    /// is being lowered. A span/size scope that opens in such a body and
    /// crosses a native list keeps a two-break remnant segment before the
    /// list in live (cc/li/size/ul, cc/li/span/ul); the same shape at the
    /// root or inside a frame keeps none. Entering any other element's
    /// children clears the depth, so only the item's own sequence counts.
    explicit_item_depth: usize,
    /// Scope positions already active when the current explicit item
    /// body began. The two-break remnant belongs to a span/size scope
    /// opened inside the item; a scope that entered the item from
    /// outside leaves no remnant before a native list in the item.
    explicit_item_entry_scopes: Vec<usize>,
}

struct ActiveScopeRevIter<'a, 't> {
    scopes: &'a [ActiveScope<'t>],
    next: Option<usize>,
}

impl<'a, 't> Iterator for ActiveScopeRevIter<'a, 't> {
    type Item = &'a ActiveScope<'t>;

    fn next(&mut self) -> Option<Self::Item> {
        let position = self.next?;
        let scope = &self.scopes[position];
        self.next = scope.previous_active;
        Some(scope)
    }
}

impl<'t> ActiveScopes<'t> {
    fn push(&mut self, kind: ScopeKind, wrapper: ScopeWrapper<'t>, scored: bool) {
        self.push_with_origin(kind, wrapper, scored, self.scopes.len());
    }

    fn push_with_origin(
        &mut self,
        kind: ScopeKind,
        wrapper: ScopeWrapper<'t>,
        scored: bool,
        origin: usize,
    ) {
        let position = self.scopes.len();
        let previous_active = self.active_tail.replace(position);
        let loose_lead = if !scored
            && matches!(kind, ScopeKind::Span | ScopeKind::Size | ScopeKind::Anchor)
        {
            self.pending_loose_lead
        } else {
            None
        };
        self.scopes.push(ActiveScope {
            wrapper,
            kind,
            scored,
            keep_closing_break: false,
            keep_trailing_break: false,
            definition_term_nested: false,
            empty_raw_remaining_units: None,
            content: ScopeContentState::default(),
            spaced_alloc: SpacedAllocState::default(),
            lifecycle: ScopeLifecycle::default(),
            loose: LooseScopeState {
                lead: loose_lead,
                ..LooseScopeState::default()
            },
            block_balance0: self.enclosing_block_depth,
            crossed_enclosing_block: false,
            origin,
            previous_active,
            next_active: None,
        });
        if let Some(previous_active) = previous_active {
            self.scopes[previous_active].next_active = Some(position);
        }
        let (tag, kind, wrapper, scored, origin) = {
            let scope = &self.scopes[position];
            (
                scope.wrapper.tag(),
                scope.kind,
                scope.wrapper.clone(),
                scope.scored,
                scope.origin,
            )
        };
        if !self.istack.iter().any(|entry| entry.tag() == tag) {
            self.istack.push(IstEntry::Scope {
                tag,
                position,
                kind,
                wrapper,
                scored,
                origin,
            });
        }
    }

    fn begin_watch(&mut self) -> usize {
        let watermark = self.scopes.len();
        self.watches.push((watermark, Vec::new()));
        watermark
    }

    fn end_watch(&mut self) -> Vec<InlineTag> {
        self.watches.pop().map(|(_, tags)| tags).unwrap_or_default()
    }

    fn mark_crossed_enclosing_block(&mut self) {
        let mut position = self.active_tail;
        while let Some(current) = position {
            let scope = &mut self.scopes[current];
            if self.enclosing_block_depth < scope.block_balance0 {
                scope.crossed_enclosing_block = true;
            }
            position = scope.previous_active;
        }
    }

    fn all_span_or_size_crossed_enclosing_block(&self) -> bool {
        let mut found = false;
        for scope in self.iter_active_rev() {
            if matches!(scope.kind, ScopeKind::Span | ScopeKind::Size) {
                found = true;
                if !scope.crossed_enclosing_block {
                    return false;
                }
            }
        }
        found
    }

    fn innermost_span_or_size_not_crossed_or_led(&self) -> bool {
        self.iter_active_rev()
            .find(|scope| matches!(scope.kind, ScopeKind::Span | ScopeKind::Size))
            .is_some_and(|scope| {
                !scope.crossed_enclosing_block && scope.loose.lead.is_none()
            })
    }

    fn innermost_span_or_size_post_center_segment(&self) -> bool {
        self.iter_active_rev()
            .find(|scope| matches!(scope.kind, ScopeKind::Span | ScopeKind::Size))
            .is_some_and(|scope| scope.loose.post_center_segment)
    }

    fn unlink(&mut self, position: usize) {
        let below = self.scopes[position].previous_active;
        let above = self.scopes[position].next_active;
        if let Some(below) = below {
            self.scopes[below].next_active = above;
        }
        if let Some(above) = above {
            self.scopes[above].previous_active = below;
        }
        if self.active_tail == Some(position) {
            self.active_tail = below;
        }
        self.scopes[position].previous_active = None;
        self.scopes[position].next_active = None;
    }

    fn drop_block_boundary_scopes(&mut self, watermark: usize, completed: &[InlineTag]) {
        let mut snapshot = Vec::new();
        let mut position = self.active_tail;
        while let Some(current) = position {
            let scope = &self.scopes[current];
            snapshot.push((current, scope.origin, scope.wrapper.tag()));
            position = scope.previous_active;
        }
        let mut drops = Vec::new();
        for &(entry, origin, tag) in &snapshot {
            if origin >= watermark
                && snapshot
                    .iter()
                    .any(|&(other_entry, other_origin, other_tag)| {
                        other_entry != entry
                            && other_origin < watermark
                            && other_tag == tag
                    })
            {
                drops.push(entry);
            }
        }
        for &(entry, origin, tag) in &snapshot {
            if origin < watermark && completed.contains(&tag) {
                drops.push(entry);
            }
        }
        for entry in &drops {
            self.unlink(*entry);
        }
        self.istack.retain(|entry| match entry {
            IstEntry::Scope { position, .. } => !drops.contains(position),
            IstEntry::Inline { .. } => true,
        });
    }

    fn sync_chain_to_istack(&mut self) {
        let mut seen: Vec<InlineTag> = Vec::with_capacity(self.istack.len());
        for position in self.active_positions() {
            let scope = &self.scopes[position];
            let tag = scope.wrapper.tag();
            let keep = !seen.contains(&tag)
                && self.istack.iter().any(|entry| entry.tag() == tag);
            if keep {
                seen.push(tag);
            } else {
                let unlinked_unscored_anchor =
                    scope.kind == ScopeKind::Anchor && !scope.scored;
                self.unlink(position);
                if unlinked_unscored_anchor {
                    self.istack_unlinked_unscored_anchor_closers += 1;
                }
            }
        }
    }

    fn record_open_instance(&mut self, event_ordinal: usize) {
        self.open_instances
            .insert(event_ordinal, self.scopes.len() - 1);
    }

    fn lineage_is_active(&self, lineage: usize) -> bool {
        let mut position = self.active_tail;
        while let Some(current) = position {
            let scope = &self.scopes[current];
            if scope.origin == lineage {
                return true;
            }
            position = scope.previous_active;
        }
        false
    }

    fn resolve_close(&self, close_ordinal: usize, tag: InlineTag) -> Option<usize> {
        if self.cell_local
            && let Some(open) = self.close_pairs.get(&close_ordinal)
            && !self.open_instances.contains_key(open)
        {
            return self.active_tail;
        }
        let orphaned = self.close_pairs.get(&close_ordinal).is_some_and(|open| {
            self.open_instances
                .get(open)
                .is_some_and(|lineage| !self.lineage_is_active(*lineage))
        });
        if orphaned {
            return self.active_tail;
        }
        self.peek_close(tag)
    }

    fn peek_close(&self, tag: InlineTag) -> Option<usize> {
        let mut position = self.active_tail;
        while let Some(current) = position {
            let scope = &self.scopes[current];
            if scope.wrapper.tag() == tag {
                return Some(current);
            }
            position = scope.previous_active;
        }
        None
    }

    fn anchor_position(&self) -> Option<usize> {
        let mut position = self.active_tail;
        while let Some(current) = position {
            if self.scopes[current].kind == ScopeKind::Anchor {
                return Some(current);
            }
            position = self.scopes[current].previous_active;
        }
        None
    }

    fn has_anchor_above(&self, position: usize) -> bool {
        let mut cursor = self.scopes[position].next_active;
        while let Some(current) = cursor {
            if self.scopes[current].kind == ScopeKind::Anchor {
                return true;
            }
            cursor = self.scopes[current].next_active;
        }
        false
    }

    fn drop_anchor_scopes(&mut self) {
        let mut positions = Vec::new();
        let mut current = self.active_tail;
        while let Some(position) = current {
            if self.scopes[position].kind == ScopeKind::Anchor {
                positions.push(position);
            }
            current = self.scopes[position].previous_active;
        }
        for position in positions {
            self.unlink(position);
        }
    }

    fn commit_close_no_reopen(&mut self, position: usize) {
        let closed = &self.scopes[position];
        let closed_origin = closed.origin;
        let closed_tag = closed.wrapper.tag();
        for (watermark, tags) in &mut self.watches {
            if closed_origin >= *watermark && !tags.contains(&closed_tag) {
                tags.push(closed_tag);
            }
        }
        let mut above = Vec::new();
        let mut cursor = self.scopes[position].next_active;
        while let Some(current) = cursor {
            above.push(current);
            cursor = self.scopes[current].next_active;
        }
        let below = self.scopes[position].previous_active;
        if let Some(below) = below {
            self.scopes[below].next_active = None;
        }
        self.active_tail = below;
        self.scopes[position].previous_active = None;
        self.scopes[position].next_active = None;
        for entry in above {
            self.scopes[entry].previous_active = None;
            self.scopes[entry].next_active = None;
        }
    }

    fn pop_istack_through_anchor(&mut self) {
        while let Some(entry) = self.istack.pop() {
            if entry.tag() == InlineTag::Anchor {
                break;
            }
        }
    }

    fn scope_has_content(&self, position: usize) -> bool {
        self.scopes[position].content.has_content
    }

    fn scope_wrapper(&self, position: usize) -> &ScopeWrapper<'t> {
        &self.scopes[position].wrapper
    }

    fn scope_is_scored(&self, position: usize) -> bool {
        self.scopes[position].scored
    }

    fn note_scope_closed(&mut self, position: usize) {
        let closed = &self.scopes[position];
        let closed_origin = closed.origin;
        let closed_tag = closed.wrapper.tag();
        for (watermark, tags) in &mut self.watches {
            if closed_origin >= *watermark && !tags.contains(&closed_tag) {
                tags.push(closed_tag);
            }
        }
    }

    fn end_scope(&mut self, position: usize) {
        self.unlink(position);
        if !self.scopes[position].content.has_content
            && let Some(parent) = self.active_tail
        {
            self.scopes[parent].content.empty_first_child = true;
        }
    }

    fn tidy_close(&mut self, tag: InlineTag) {
        let mut ended: Vec<usize> = Vec::new();
        let mut insert_at: Option<usize> = None;
        while let Some(top) = self.active_tail {
            let top_tag = self.scopes[top].wrapper.tag();
            if top_tag == tag {
                if let Some(IstEntry::Scope { position, .. }) = self.istack.pop()
                    && Some(position) == self.heading.wrapper
                    && Some(top) != self.heading.wrapper
                {
                    self.heading.wrapper_dying = true;
                }
                self.end_scope(top);
                ended.push(top);
                break;
            }
            let element_index =
                self.istack.iter().rposition(|entry| entry.tag() == top_tag);
            let close_index = self.istack.iter().position(|entry| entry.tag() == tag);
            match (element_index, close_index) {
                (Some(element), Some(close)) if close < element => {
                    self.istack.swap(element, close);
                    insert_at = Some(close);
                    self.end_scope(top);
                    ended.push(top);
                }
                _ => {
                    self.istack.pop();
                    self.end_scope(top);
                    ended.push(top);
                    break;
                }
            }
        }
        if ended.is_empty() {
            return;
        }
        let mut reopened: Vec<usize> = Vec::new();
        if let Some(at) = insert_at {
            let entries: Vec<(ScopeKind, ScopeWrapper<'t>, bool, usize, Option<usize>)> =
                self.istack
                    .iter()
                    .skip(at)
                    .map(|entry| match entry {
                        IstEntry::Scope {
                            position,
                            kind,
                            wrapper,
                            scored,
                            origin,
                            ..
                        } => (*kind, wrapper.clone(), *scored, *origin, Some(*position)),
                        IstEntry::Inline { wrapper, .. } => (
                            scope_kind_of_wrapper(wrapper),
                            wrapper.clone(),
                            false,
                            self.scopes.len(),
                            None,
                        ),
                    })
                    .collect();
            let remaining =
                MAX_ACTIVE_INLINE_SCOPES.saturating_sub(self.iter_active_rev().count());
            for (kind, wrapper, scored, origin, source) in
                entries.into_iter().take(remaining)
            {
                self.push_with_origin(kind, wrapper, scored, origin);
                if let Some(source) = source {
                    reopened.push(source);
                }
            }
        }
        for position in &ended {
            if !reopened.contains(position) {
                self.note_scope_closed(*position);
            }
        }
        self.leading_space_moves_out = ended.len() >= 2;
    }

    fn istack_push_inline(&mut self, tag: InlineTag, wrapper: ScopeWrapper<'t>) {
        if !self.istack.iter().any(|entry| entry.tag() == tag) {
            self.istack.push(IstEntry::Inline { tag, wrapper });
        }
    }

    /// Retract the Inline istack entry for `tag` that
    /// `istack_push_inline` added for a container whose children are being
    /// lowered, without disturbing entries the children themselves pushed.
    /// A plain `pop()` removes the last entry, which is a child scope in
    /// cases like `**[[span]] ...` where a span opens inside the bold
    /// segment and survives past the explicit list (strong-x family): the
    /// lost stack entry made `sync_chain_to_istack` drop the span scope at
    /// the list, breaking its reopening in the items.
    fn istack_retract_inline(&mut self, tag: InlineTag) {
        if let Some(index) = self.istack.iter().rposition(|entry| {
            entry.tag() == tag && matches!(entry, IstEntry::Inline { .. })
        }) {
            self.istack.remove(index);
        }
    }

    fn apply_subtree_istack(&mut self, element: &mut Element<'t>) {
        if let Some((tag, wrapper)) = inline_scope_parts(element) {
            self.istack_push_inline(tag, wrapper);
            if let Some(children) = subtree_children_mut(element) {
                for child in children {
                    self.apply_subtree_istack(child);
                }
            }
            // A stopped pre-list segment (see `WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER`)
            // must leave the enclosing scope's stack entry in place: the
            // scope survives into the list items on live, unlike an ordinary
            // underline/strike segment (which shares the `Span` tag and ends
            // the scope when it closes).
            if stopped_pre_segment(element) {
                clear_stop_marker(element);
            } else {
                self.istack.pop();
            }
        } else if let Some(children) = subtree_children_mut(element) {
            for child in children {
                self.apply_subtree_istack(child);
            }
        }
    }

    fn innermost_scope_keeping_leading_space(&self) -> Option<usize> {
        let mut position = self.active_tail;
        while let Some(current) = position {
            let scope = &self.scopes[current];
            if scope.content.has_content || scope.content.empty_first_child {
                return Some(current);
            }
            position = scope.previous_active;
        }
        None
    }

    fn iter_active_rev(&self) -> ActiveScopeRevIter<'_, 't> {
        ActiveScopeRevIter {
            scopes: &self.scopes,
            next: self.active_tail,
        }
    }

    fn mark_active_content(&mut self) {
        let mut position = self.active_tail;
        while let Some(current) = position {
            self.scopes[current].content.has_content = true;
            self.scopes[current].lifecycle.state = ScopeMaterialization::Materialized;
            self.scopes[current].lifecycle.ever_materialized = true;
            position = self.scopes[current].previous_active;
        }
    }

    fn note_spaced_alloc_unit(&mut self) {
        if let Some(tail) = self.active_tail {
            self.scopes[tail].spaced_alloc.note_unit();
        }
    }

    fn note_spaced_alloc_separator(&mut self) {
        if let Some(tail) = self.active_tail {
            self.scopes[tail].spaced_alloc.note_separator();
        }
    }

    /// Record an empty span/size scope that just closed as an empty-inline
    /// unit of its parent scope. If that completes a spaced empty-inline
    /// allocation for the parent, protect the parent's already-materialised
    /// container in `output` with `RETAIN_EMPTY_SPAN` before the closing
    /// handler's trailing-space trims can pop it.
    fn note_closed_empty_unit(&mut self, closed: usize, output: &mut [Element<'t>]) {
        let Some(parent) = self.scopes[closed].previous_active else {
            return;
        };
        self.scopes[parent].spaced_alloc.note_unit();
        if self.scopes[parent].spaced_alloc.qualified() {
            let wrapper = self.scopes[parent].wrapper.clone();
            retain_tail_scope_container(output, &wrapper);
        }
    }

    /// The implicit Wikidot heading wrapper span, seated below the scopes it
    /// closes. It is never popped by a heading-line span closer.
    fn push_heading_wrapper(&mut self) -> usize {
        self.push_with_origin(
            ScopeKind::Span,
            ScopeWrapper::Container {
                ctype: ContainerType::Span,
                attributes: AttributeMap::new(),
            },
            false,
            usize::MAX - 1,
        );
        self.scopes.len() - 1
    }

    fn ensure_scope_in_istack(&mut self, position: usize) {
        let scope = &self.scopes[position];
        let tag = scope.wrapper.tag();
        if self.istack.iter().any(|entry| entry.tag() == tag) {
            return;
        }
        let (tag, kind, wrapper, scored, origin) = (
            tag,
            scope.kind,
            scope.wrapper.clone(),
            scope.scored,
            scope.origin,
        );
        self.istack.push(IstEntry::Scope {
            tag,
            position,
            kind,
            wrapper,
            scored,
            origin,
        });
    }

    fn pop_pending_above_heading_wrapper(&mut self) -> Option<usize> {
        let wrapper = self.heading.wrapper?;
        let mut position = self.active_tail;
        while let Some(current) = position {
            if current == wrapper {
                return None;
            }
            if self.scopes[current].wrapper.tag() == InlineTag::Span {
                return Some(current);
            }
            position = self.scopes[current].previous_active;
        }
        None
    }

    fn any_live_unmaterialized(&self) -> bool {
        let mut position = self.active_tail;
        while let Some(current) = position {
            let scope = &self.scopes[current];
            if scope.lifecycle.state == ScopeMaterialization::LiveUnmaterialized {
                return true;
            }
            position = scope.previous_active;
        }
        false
    }

    fn copies_from(&self, position: usize) -> Vec<Element<'t>> {
        let positions = self.active_positions();
        let Some(index) = positions.iter().position(|entry| *entry == position) else {
            return Vec::new();
        };
        let mut copies: Vec<Element<'t>> = Vec::new();
        for entry in positions[index..].iter().rev() {
            copies = vec![self.scopes[*entry].wrapper.wrap(copies)];
        }
        copies
    }

    fn any_unmaterialized(&self) -> bool {
        let mut position = self.active_tail;
        while let Some(current) = position {
            if self.scopes[current].lifecycle.state != ScopeMaterialization::Materialized
            {
                return true;
            }
            position = self.scopes[current].previous_active;
        }
        false
    }

    fn pend_all(&mut self) {
        let mut position = self.active_tail;
        while let Some(current) = position {
            self.scopes[current].lifecycle.state = ScopeMaterialization::Pending;
            position = self.scopes[current].previous_active;
        }
    }

    fn enter_block(&mut self) {
        let mut position = self.active_tail;
        while let Some(current) = position {
            self.scopes[current].lifecycle.state =
                ScopeMaterialization::LiveUnmaterialized;
            position = self.scopes[current].previous_active;
        }
    }

    fn scope_materialized(&self, position: usize) -> bool {
        self.scopes[position].lifecycle.state == ScopeMaterialization::Materialized
    }

    fn scope_is_pending(&self, position: usize) -> bool {
        self.scopes[position].lifecycle.state == ScopeMaterialization::Pending
    }

    fn kill_from(&mut self, position: usize) {
        let mut killed = Vec::new();
        let mut cursor = Some(position);
        while let Some(current) = cursor {
            killed.push(current);
            cursor = self.scopes[current].next_active;
        }
        for &entry in &killed {
            let closed = &self.scopes[entry];
            let closed_origin = closed.origin;
            let closed_tag = closed.wrapper.tag();
            for (watermark, tags) in &mut self.watches {
                if closed_origin >= *watermark && !tags.contains(&closed_tag) {
                    tags.push(closed_tag);
                }
            }
        }
        let below = self.scopes[position].previous_active;
        if let Some(below) = below {
            self.scopes[below].next_active = None;
        }
        if self.active_tail.is_some_and(|tail| killed.contains(&tail)) {
            self.active_tail = below;
        }
        for &entry in &killed {
            self.scopes[entry].previous_active = None;
            self.scopes[entry].next_active = None;
        }
        self.istack.retain(|entry| match entry {
            IstEntry::Scope { position, .. } => !killed.contains(position),
            IstEntry::Inline { .. } => true,
        });
    }

    fn advance_size_empty_raw_unit(&mut self) {
        let mut expired = Vec::new();
        let mut cursor = self.active_tail;
        while let Some(position) = cursor {
            let scope = &mut self.scopes[position];
            cursor = scope.previous_active;
            if scope.kind == ScopeKind::Size
                && let Some(remaining) = scope.empty_raw_remaining_units.as_mut()
            {
                *remaining = remaining.saturating_sub(1);
                if *remaining == 0 {
                    expired.push(position);
                }
            }
        }
        for position in expired {
            self.kill_scope(position);
            self.early_closed_size_closers += 1;
        }
    }

    fn kill_scope(&mut self, position: usize) {
        let closed = &self.scopes[position];
        let closed_origin = closed.origin;
        let closed_tag = closed.wrapper.tag();
        for (watermark, tags) in &mut self.watches {
            if closed_origin >= *watermark && !tags.contains(&closed_tag) {
                tags.push(closed_tag);
            }
        }
        self.unlink(position);
        self.istack.retain(|entry| match entry {
            IstEntry::Scope {
                position: entry_position,
                ..
            } => *entry_position != position,
            IstEntry::Inline { .. } => true,
        });
    }

    fn kill_superseded_scope(&mut self, outer: usize, inner: usize) {
        if let Some(entry) = self.istack.iter_mut().find(|entry| {
            matches!(entry, IstEntry::Scope { position, .. } if *position == outer)
        }) {
            let scope = &self.scopes[inner];
            *entry = IstEntry::Scope {
                tag: scope.wrapper.tag(),
                position: inner,
                kind: scope.kind,
                wrapper: scope.wrapper.clone(),
                scored: scope.scored,
                origin: scope.origin,
            };
        }
        self.kill_scope(outer);
    }

    fn retire_innermost_color_scope(&mut self) {
        let mut current = self.active_tail;
        while let Some(position) = current {
            if matches!(self.scopes[position].wrapper, ScopeWrapper::Color { .. }) {
                self.kill_scope(position);
                return;
            }
            current = self.scopes[position].previous_active;
        }
    }

    fn retire_size_scopes(&mut self) {
        let mut retired = Vec::new();
        let mut current = self.active_tail;
        while let Some(position) = current {
            current = self.scopes[position].previous_active;
            if self.scopes[position].kind == ScopeKind::Size {
                retired.push(position);
            }
        }
        for position in retired {
            self.kill_scope(position);
        }
    }

    fn kill_definition_term_nested_span_scopes(&mut self) {
        let mut positions = Vec::new();
        let mut current = self.active_tail;
        while let Some(position) = current {
            current = self.scopes[position].previous_active;
            if self.scopes[position].definition_term_nested {
                positions.push(position);
            }
        }
        for position in positions {
            self.kill_scope(position);
        }
    }

    fn retire_span_scopes(&mut self) {
        let mut retired = Vec::new();
        let mut current = self.active_tail;
        while let Some(position) = current {
            current = self.scopes[position].previous_active;
            if self.scopes[position].kind == ScopeKind::Span {
                retired.push(position);
            }
        }
        for position in retired {
            self.kill_scope(position);
        }
    }

    fn nested_empty_copies(&self) -> Vec<Element<'t>> {
        let mut copies: Vec<Element<'t>> = Vec::new();
        for position in self.active_positions() {
            copies = vec![self.scopes[position].wrapper.wrap(copies)];
        }
        copies
    }

    fn has_anchor_scope(&self) -> bool {
        self.anchor_position().is_some()
    }

    fn has_active_scope(&self) -> bool {
        self.active_tail.is_some()
    }

    fn has_size_scope(&self) -> bool {
        let mut position = self.active_tail;
        while let Some(current) = position {
            if self.scopes[current].kind == ScopeKind::Size {
                return true;
            }
            position = self.scopes[current].previous_active;
        }
        false
    }

    /// Whether a span or size scope is open (sptail: post-list blank tails
    /// keep their breaks inside those scopes; other scope kinds alone do
    /// not take the blank-tail path).
    fn has_scored_span_scope(&self) -> bool {
        self.iter_active_rev()
            .any(|scope| scope.kind == ScopeKind::Span && scope.scored)
    }

    fn has_span_or_size_scope(&self) -> bool {
        let mut position = self.active_tail;
        while let Some(current) = position {
            if matches!(self.scopes[current].kind, ScopeKind::Span | ScopeKind::Size) {
                return true;
            }
            position = self.scopes[current].previous_active;
        }
        false
    }

    fn reopens_span(&self) -> bool {
        self.istack
            .iter()
            .any(|entry| entry.tag() == InlineTag::Span)
    }

    fn has_unscored_span_or_size_scope(&self) -> bool {
        let mut position = self.active_tail;
        while let Some(current) = position {
            let scope = &self.scopes[current];
            if !scope.scored
                && !scope.crossed_enclosing_block
                && matches!(scope.kind, ScopeKind::Span | ScopeKind::Size)
            {
                return true;
            }
            position = scope.previous_active;
        }
        false
    }

    fn active_scopes_all_span_size(&self) -> bool {
        let mut position = self.active_tail;
        while let Some(current) = position {
            if !matches!(self.scopes[current].kind, ScopeKind::Span | ScopeKind::Size) {
                return false;
            }
            position = self.scopes[current].previous_active;
        }
        true
    }

    fn outer_active_position(&self) -> Option<usize> {
        let mut position = self.active_tail?;
        while let Some(previous) = self.scopes[position].previous_active {
            position = previous;
        }
        Some(position)
    }

    fn active_positions(&self) -> Vec<usize> {
        let mut positions = Vec::new();
        let mut current = self.outer_active_position();
        while let Some(position) = current {
            positions.push(position);
            current = self.scopes[position].next_active;
        }
        positions
    }

    fn has_scored_scope(&self) -> bool {
        self.iter_active_rev().any(|scope| scope.scored)
    }

    fn wikidot_label_spans(&self) -> Vec<AttributeMap<'t>> {
        let mut spans = self
            .iter_active_rev()
            .filter(|scope| matches!(scope.kind, ScopeKind::Size | ScopeKind::Span))
            .filter_map(|scope| match &scope.wrapper {
                ScopeWrapper::Container { attributes, .. } => Some(attributes.clone()),
                ScopeWrapper::Color { .. } => None,
                ScopeWrapper::Anchor { .. } => None,
            })
            .collect::<Vec<_>>();
        spans.reverse();
        spans
    }

    fn wikidot_collapsible_label_spans(&self) -> Vec<AttributeMap<'t>> {
        self.wikidot_label_spans().into_iter().take(1).collect()
    }

    fn wikidot_size_label_spans(&self) -> Vec<AttributeMap<'t>> {
        let mut spans = self
            .iter_active_rev()
            .filter(|scope| scope.kind == ScopeKind::Size)
            .filter_map(|scope| match &scope.wrapper {
                ScopeWrapper::Container { attributes, .. } => Some(attributes.clone()),
                ScopeWrapper::Color { .. } => None,
                ScopeWrapper::Anchor { .. } => None,
            })
            .collect::<Vec<_>>();
        spans.reverse();
        spans
    }

    fn scope_wrappers(&self) -> Vec<(ContainerType, AttributeMap<'t>)> {
        self.iter_active_rev()
            .filter(|scope| matches!(scope.kind, ScopeKind::Size | ScopeKind::Span))
            .filter_map(|scope| match &scope.wrapper {
                ScopeWrapper::Container { ctype, attributes } => {
                    Some((*ctype, attributes.clone()))
                }
                ScopeWrapper::Color { .. } => None,
                ScopeWrapper::Anchor { .. } => None,
            })
            .collect()
    }

    fn label_scope_count(&self) -> usize {
        self.iter_active_rev()
            .filter(|scope| matches!(scope.kind, ScopeKind::Size | ScopeKind::Span))
            .count()
    }

    fn identical_scope_positions(
        &self,
        kind: ScopeKind,
        ctype: ContainerType,
        attributes: &AttributeMap<'t>,
        scored: bool,
    ) -> Vec<usize> {
        self.active_positions()
            .into_iter()
            .filter(|position| {
                let scope = &self.scopes[*position];
                scope.kind == kind
                    && scope.scored == scored
                    && matches!(
                        &scope.wrapper,
                        ScopeWrapper::Container {
                            ctype: existing_ctype,
                            attributes: existing,
                        } if *existing_ctype == ctype && existing == attributes
                    )
            })
            .collect()
    }

    fn retire_scope_by_lineage(&mut self, lineage: usize) {
        let mut position = self.active_tail;
        while let Some(current) = position {
            if self.scopes[current].origin == lineage {
                self.unlink(current);
                return;
            }
            position = self.scopes[current].previous_active;
        }
    }

    fn bibliography_wrappers(&self) -> Vec<BibliographyScopeWrapper<'t>> {
        self.active_positions()
            .into_iter()
            .filter_map(|position| match &self.scopes[position].wrapper {
                ScopeWrapper::Container { ctype, attributes } => {
                    Some(BibliographyScopeWrapper::Container {
                        ctype: *ctype,
                        attributes: attributes.clone(),
                    })
                }
                ScopeWrapper::Color { color, background } => {
                    Some(BibliographyScopeWrapper::Color {
                        color: color.clone(),
                        background: *background,
                    })
                }
                ScopeWrapper::Anchor { .. } => None,
            })
            .collect()
    }
}

struct BibliographyLowering<'b, 't> {
    bibliographies: &'b mut BibliographyList<'t>,
    lowered: &'b mut Vec<bool>,
}

/// Whether an element ends an open anchor scope during lowering.
///
/// This follows `wikidot_inline_closes_anchor`, with one refinement: a
/// bibliography citation renders as a link only when its label resolves
/// to an item in the page's bibliographies. An unresolved citation
/// renders as an error span, which live keeps inside an open anchor
/// instead of closing the anchor before it. When no bibliography
/// context is available (footnote and bibliography-item lowering),
/// citations keep the unconditional behavior.
fn wikidot_element_closes_anchor_scope<'t>(
    element: &Element<'t>,
    bib: &Option<BibliographyLowering<'_, 't>>,
) -> bool {
    if !wikidot_inline_closes_anchor(element) {
        return false;
    }
    if let Element::BibliographyCite { label, .. } = element
        && let Some(bib) = bib
    {
        return bib.bibliographies.get_reference(label).is_some();
    }
    true
}

fn wrap_post_module_span_size_runs<'t>(elements: &mut [Element<'t>]) {
    let mut index = 1;
    while index < elements.len() {
        if matches!(elements[index - 1], Element::Module(_))
            && matches!(
                &elements[index],
                Element::Container(c)
                    if matches!(c.ctype(), ContainerType::Span | ContainerType::Size)
            )
        {
            let elem = mem::replace(&mut elements[index], Element::LineBreak);
            elements[index] = Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                vec![elem],
                AttributeMap::new(),
            )));
        }
        index += 1;
    }
}

#[cfg(test)]
fn lower_wikidot_inline_size_scopes<'t>(elements: &mut Vec<Element<'t>>) {
    lower_wikidot_inline_size_scopes_with_bibliographies(elements, None, false);
}

fn repair_wikidot_crossed_div_collapsible_whitespace<'t>(
    elements: &mut Vec<Element<'t>>,
) {
    for element in elements.iter_mut() {
        match element {
            Element::Collapsible(collapsible) => {
                repair_wikidot_crossed_div_collapsible_whitespace(
                    &mut collapsible.elements,
                );
                if collapsible
                    .attributes
                    .remove(crate::tree::WIKIDOT_COLLAPSIBLE_CROSSED_DIV_MARKER)
                    .is_some()
                {
                    collapsible
                        .elements
                        .push(Element::Text(Cow::Borrowed("\n\n")));
                }
            }
            _ => visit_children_mut(element, &mut |children| {
                repair_wikidot_crossed_div_collapsible_whitespace(children);
            }),
        }
    }
}

fn repair_wikidot_crossed_newline_scope_tail<'t>(elements: &mut Vec<Element<'t>>) {
    for element in elements.iter_mut() {
        visit_children_mut(element, &mut |children| {
            repair_wikidot_crossed_newline_scope_tail(children);
        });
    }
    let mut index = 0;
    while index + 1 < elements.len() {
        let Some(inner_ctype) = crossed_tail_inner_ctype(&elements[index]) else {
            index += 1;
            continue;
        };
        let copy_index = index + 1;
        let remove_space = matches!(
            elements.get(copy_index),
            Some(Element::Text(text)) if text.as_ref() == " "
        ) && matches!(
            elements.get(copy_index + 1),
            Some(Element::Container(container))
                if format_kind_of(container.ctype()) == Some(inner_ctype)
        );
        if remove_space {
            elements.remove(copy_index);
        }
        let copy_matches = matches!(
            elements.get(copy_index),
            Some(Element::Container(container))
                if format_kind_of(container.ctype()) == Some(inner_ctype)
                    && matches!(
                        container.ctype(),
                        ContainerType::Underline | ContainerType::Strikethrough
                    )
        );
        if copy_matches {
            let Some(Element::Container(container)) = elements.get(copy_index) else {
                unreachable!();
            };
            let copied_children = container.elements().to_vec();
            elements.splice(copy_index..copy_index + 1, copied_children);
        }
        index = copy_index;
    }
}

fn repair_wikidot_blockquote_crossed_malformed_block<'t>(
    elements: &mut Vec<Element<'t>>,
    in_blockquote: bool,
) {
    for element in elements.iter_mut() {
        let nested = in_blockquote
            || matches!(
                element,
                Element::Container(container)
                    if container.ctype() == ContainerType::Blockquote
            );
        visit_children_mut(element, &mut |children| {
            repair_wikidot_blockquote_crossed_malformed_block(children, nested);
        });
    }
    if !in_blockquote {
        return;
    }
    let mut index = 0;
    while index + 3 < elements.len() {
        let valid_outer = matches!(
            elements.get(index),
            Some(Element::Container(container))
                if format_kind_of(container.ctype()).is_some()
                    && container.elements().len() == 2
                    && container
                        .elements()
                        .iter()
                        .all(|element| matches!(element, Element::LineBreak))
        );
        if !valid_outer {
            index += 1;
            continue;
        }
        let mut open = index + 1;
        let leading_space = matches!(
            elements.get(open),
            Some(Element::Text(text)) if text.as_ref() == " "
        );
        if leading_space {
            open += 1;
        }
        let crosses = open + 2 < elements.len()
            && matches!(elements.get(open), Some(Element::Text(text)) if text.as_ref() == "[[")
            && matches!(elements.get(open + 1), Some(Element::Text(text)) if !text.trim().is_empty())
            && matches!(elements.get(open + 2), Some(Element::Text(text)) if text.as_ref() == "]]");
        if !crosses {
            index += 1;
            continue;
        }
        let Some(Element::Container(container)) = elements.get_mut(index) else {
            unreachable!();
        };
        container.elements_mut().pop();
        if leading_space {
            elements.remove(index + 1);
        }
        index += 1;
    }
}

fn crossed_tail_inner_ctype(element: &Element<'_>) -> Option<InlineFormatKind> {
    let Element::Container(outer) = element else {
        return None;
    };
    format_kind_of(outer.ctype())?;
    let Element::Container(inner) = outer.elements().last()? else {
        return None;
    };
    let kind = format_kind_of(inner.ctype())?;
    (inner.ctype() != outer.ctype()
        && inner.elements().iter().all(|element| {
            matches!(element, Element::LineBreak | Element::LineBreaks(_))
        }))
    .then_some(kind)
}

fn scan_element_features(element: &Element<'_>, features: &mut u32) {
    if crossed_tail_inner_ctype(element).is_some() {
        *features |= TREE_FEAT_CROSSED_TAIL;
    }
    match element {
        Element::LiteralText(_) => *features |= TREE_FEAT_LITERAL_TEXT,
        Element::Collapsible(collapsible) => {
            *features |= TREE_FEAT_COLLAPSIBLE;
            scan_slice_features(&collapsible.elements, features);
        }
        Element::Container(container) => {
            match container.ctype() {
                ContainerType::Span => *features |= TREE_FEAT_SPAN,
                ContainerType::Blockquote => *features |= TREE_FEAT_BLOCKQUOTE,
                ContainerType::Header(_) => *features |= TREE_FEAT_HEADER,
                _ => {}
            }
            scan_slice_features(container.elements(), features);
        }
        Element::Table(table) => {
            for row in &table.rows {
                for cell in &row.cells {
                    scan_slice_features(&cell.elements, features);
                }
            }
        }
        Element::TabView(tabs) => {
            for item in tabs {
                scan_slice_features(item.elements(), features);
            }
        }
        Element::Anchor { elements, .. } => scan_slice_features(elements, features),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            scan_slice_features(elements, features)
        }
        Element::Include(include) => scan_slice_features(&include.elements, features),
        Element::WikidotBlockFrame(frame) => {
            scan_slice_features(&frame.children, features);
        }
        Element::List {
            items,
            wikidot_explicit_block,
            ..
        } => {
            *features |= TREE_FEAT_LIST;
            if *wikidot_explicit_block {
                *features |= TREE_FEAT_EXPLICIT_LIST;
            }
            for item in items.iter() {
                match item {
                    ListItem::Elements { elements, .. } => {
                        scan_slice_features(elements, features);
                    }
                    ListItem::SubList { element } => {
                        scan_element_features(element, features);
                    }
                }
            }
        }
        Element::DefinitionList(items) => {
            for item in items {
                scan_slice_features(&item.key_elements, features);
                scan_slice_features(&item.value_elements, features);
            }
        }
        Element::Partial(partial) => match partial {
            PartialElement::InlineAnchorOpen(..) => *features |= TREE_FEAT_ANCHOR_OPEN,
            PartialElement::WikidotFoster(elements) => {
                *features |= TREE_FEAT_FOSTER;
                scan_slice_features(elements, features);
            }
            PartialElement::ListItem(ListItem::Elements { elements, .. }) => {
                scan_slice_features(elements, features);
            }
            PartialElement::ListItem(ListItem::SubList { element }) => {
                scan_element_features(element, features);
            }
            PartialElement::TableRow(row) => {
                for cell in &row.cells {
                    scan_slice_features(&cell.elements, features);
                }
            }
            PartialElement::TableCell(cell) => {
                scan_slice_features(&cell.elements, features)
            }
            PartialElement::WikidotCollapsibleTail(elements) => {
                scan_slice_features(elements, features);
            }
            PartialElement::Tab(tab) => scan_slice_features(&tab.elements, features),
            PartialElement::RubyText(ruby_text) => {
                scan_slice_features(&ruby_text.elements, features);
            }
            _ => {}
        },
        _ => {}
    }
}

fn scan_slice_features(elements: &[Element<'_>], features: &mut u32) {
    for element in elements {
        scan_element_features(element, features);
    }
}

pub(crate) fn scan_tree_features(elements: &[Element<'_>]) -> u32 {
    let mut features = 0;
    scan_slice_features(elements, &mut features);
    features
}

/// The number of breaks after a final explicit list whose preceding run stands
/// outside any paragraph.
fn breaks_after_final_list_with_bare_lead(elements: &[Element<'_>]) -> Option<usize> {
    let list = elements
        .iter()
        .rposition(|element| *element != Element::LineBreak)?;
    let bare_lead = matches!(
        elements[list],
        Element::List {
            wikidot_explicit_block: true,
            ..
        }
    ) && elements[..list].last().is_some_and(|lead| {
        lead.paragraph_safe()
            && scan_tree_features(std::slice::from_ref(lead)) & TREE_FEAT_EXPLICIT_LIST
                == 0
    });
    bare_lead.then_some(elements.len() - list - 1)
}

/// Whether inline formatting that opens before an explicit list closes in or
/// after it.
fn format_crosses_explicit_list(elements: &[Element<'_>]) -> bool {
    elements.iter().any(|element| {
        let formats = match element {
            Element::Color(_) => true,
            Element::Container(container) => {
                container.ctype() == ContainerType::Paragraph
                    || format_kind_of(container.ctype()).is_some()
            }
            _ => false,
        };
        formats
            && scan_tree_features(std::slice::from_ref(element)) & TREE_FEAT_EXPLICIT_LIST
                != 0
    })
}

pub(crate) fn lower_wikidot_inline_size_scopes_with_bibliographies<'t>(
    elements: &mut Vec<Element<'t>>,
    mut bibliographies: Option<&mut BibliographyList<'t>>,
    row_suffix: bool,
) -> Vec<bool> {
    let breaks_after_bare_lead_list = breaks_after_final_list_with_bare_lead(elements);
    let format_crosses_explicit_list = format_crosses_explicit_list(elements);
    flatten_crossing_inline_containers(elements);
    if scan_tree_features(elements) & TREE_FEAT_ANCHOR_OPEN != 0 {
        collapse_empty_anchor_multiplicity(elements);
        flatten_anchor_crossing_inline_containers(elements);
    }
    build_wikidot_block_frames(elements, true, row_suffix);
    let mut lowered = Vec::new();
    let (valid, close_pairs) = match bibliographies.as_deref_mut() {
        Some(list) => {
            lowered = vec![false; list.slice().len()];
            for bibliography in list.slice_mut() {
                for (_, items) in bibliography.slice_mut() {
                    flatten_crossing_inline_containers(items);
                    flatten_anchor_crossing_inline_containers(items);
                    build_wikidot_bibliography_frames(items, row_suffix);
                }
            }
            collect_valid_scope_pairs_with_bibliographies(elements, list)
        }
        None => collect_valid_scope_pairs(elements),
    };

    let mut ordinal = 0;
    let mut active = ActiveScopes {
        close_pairs,
        drop_empty_inline_owner_paragraph: true,
        breaks_after_bare_lead_list,
        format_crosses_explicit_list,
        ..Default::default()
    };
    let mut trim_next_break = false;
    let mut bib = bibliographies.map(|list| BibliographyLowering {
        bibliographies: list,
        lowered: &mut lowered,
    });
    lower_root_sequence(
        elements,
        &valid,
        &mut ordinal,
        &mut active,
        &mut trim_next_break,
        &mut bib,
    );
    let features = scan_tree_features(elements);
    if features & TREE_FEAT_SPAN != 0 {
        suppress_wikidot_colon_definition_empty_span_retains(elements);
    }
    drop_empty_inline_scopes(elements);
    drop_vanished_paragraphs(elements);
    repair_wikidot_scope_block_seams(elements);
    repair_tabview_scope_trail(elements, true);
    wrap_post_module_span_size_runs(elements);
    if features & TREE_FEAT_EXPLICIT_LIST != 0 {
        split_lists_out_of_paragraphs(elements);
    }
    if features & TREE_FEAT_FOSTER != 0 {
        splice_wikidot_foster(elements);
    }
    rewrite_block_chunk_prefix(elements, BlockChunkCtx::Block);
    if features & TREE_FEAT_EXPLICIT_LIST != 0 && features & TREE_FEAT_SPAN != 0 {
        for idx in 0..elements.len().saturating_sub(1) {
            let next_list_starts_with_same_span = match (
                &elements[idx],
                &elements[idx + 1],
            ) {
                (
                    Element::Container(span),
                    Element::List {
                        wikidot_explicit_block: true,
                        items,
                        ..
                    },
                ) if span.ctype() == ContainerType::Span => {
                    matches!(
                        items.first(),
                        Some(ListItem::Elements { elements: li_elems, attributes: li_attrs })
                        if li_attrs.get().get("style").is_none()
                            && matches!(
                                li_elems.first(),
                                Some(Element::Container(li_span))
                                    if li_span.ctype() == ContainerType::Span
                                        && li_span.attributes() == span.attributes()
                            )
                    )
                }
                _ => false,
            };
            if next_list_starts_with_same_span
                && let Element::Container(span) = &mut elements[idx]
            {
                let span_elems = span.elements_mut();
                if matches!(span_elems.last(), Some(Element::LineBreak))
                    && span_elems.len() >= 2
                    && !matches!(
                        span_elems.get(span_elems.len() - 2),
                        Some(Element::LineBreak | Element::LineBreaks(_))
                    )
                {
                    span_elems.pop();
                }
            }
        }
    }
    if features & TREE_FEAT_COLLAPSIBLE != 0 {
        repair_wikidot_crossed_div_collapsible_whitespace(elements);
    }
    if features & TREE_FEAT_CROSSED_TAIL != 0 {
        repair_wikidot_crossed_newline_scope_tail(elements);
    }
    if features & TREE_FEAT_BLOCKQUOTE != 0 {
        repair_wikidot_blockquote_crossed_malformed_block(elements, false);
    }
    lowered
}

pub(crate) fn lower_wikidot_inline_size_scopes_inline<'t>(
    elements: &mut Vec<Element<'t>>,
    row_suffix: bool,
) {
    flatten_crossing_inline_containers(elements);
    collapse_empty_anchor_multiplicity(elements);
    flatten_anchor_crossing_inline_containers(elements);
    // A collapsible shell still open at the end of a footnote body never
    // received its close (the close was spent crossing a table splice),
    // and live leaves it unclosed, exactly like at the page root
    // (stalesweep moved source, muse-probe-smv-p1/p6). The footnote body
    // top level is therefore a scope root; nested assemblies keep
    // synthesizing closes (a cell's note close lands that way).
    build_wikidot_block_frames(elements, true, row_suffix);
    let (valid, close_pairs) = collect_valid_scope_pairs(elements);

    let mut ordinal = 0;
    let mut active = ActiveScopes {
        close_pairs,
        ..Default::default()
    };
    let mut trim_next_break = false;
    lower_sequence(
        elements,
        &valid,
        &mut ordinal,
        &mut active,
        &mut trim_next_break,
        &mut None,
        LowerSeqFlags {
            root_structural_boundary: false,
            segment: false,
            bare_root: false,
            after_collapsible: false,
            after_table: false,
            after_closed_block: false,
        },
    );
    eject_segment_trailing_space(elements);
    drop_empty_inline_scopes(elements);
    drop_vanished_paragraphs(elements);
    splice_wikidot_foster(elements);
    rewrite_block_chunk_prefix(elements, BlockChunkCtx::Block);
}

pub(crate) fn lower_wikidot_bibliography_scopes<'t>(bibliography: &mut Bibliography<'t>) {
    for (_, elements) in bibliography.slice_mut() {
        flatten_crossing_inline_containers(elements);
        flatten_anchor_crossing_inline_containers(elements);
        build_wikidot_bibliography_frames(elements, false);
    }
    let mut ordinal = 0;
    let mut pending = PendingScopes::default();
    let mut valid = BTreeSet::new();
    for (_, elements) in bibliography.slice() {
        collect_valid_pairs(elements, &mut ordinal, &mut pending, &mut valid, None, true);
    }
    pending.finish_weak(&mut valid);

    let mut active = ActiveScopes {
        close_pairs: pending.pairs,
        ..Default::default()
    };
    let mut ordinal = 0;
    let mut trim_next_break = false;
    let mut reopened = Vec::with_capacity(bibliography.slice().len());
    for (_, elements) in bibliography.slice_mut() {
        reopened.push(active.bibliography_wrappers());
        lower_sequence(
            elements,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
            LowerSeqFlags {
                root_structural_boundary: false,
                segment: false,
                bare_root: false,
                after_collapsible: false,
                after_table: false,
                after_closed_block: false,
            },
        );
        eject_segment_trailing_space(elements);
        drop_empty_inline_scopes(elements);
        splice_wikidot_foster(elements);
        rewrite_block_chunk_prefix(elements, BlockChunkCtx::Block);
    }
    bibliography.set_reopened_wrappers(reopened);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlockChunkCtx {
    Item,
    Paragraph,
    /// Anywhere else: materialise the paragraph wrapper live emits.
    Block,
}

/// A frame whose body is a run of block chunks on live: a marked pre-list
/// segment inside one is paragraph-wrapped there too (a `div`/`note`/quote/
/// collapsible body renders `<p>`), unlike a bare in-item segment.
fn block_chunk_prefix_frame_resets_item<'t>(element: &Element<'t>) -> bool {
    match element {
        Element::Container(container) => matches!(
            container.ctype(),
            ContainerType::Div
                | ContainerType::Note
                | ContainerType::Blockquote
                | ContainerType::Paragraph
                | ContainerType::Align(_)
                | ContainerType::Header(_)
        ),
        Element::Table(_) => false,
        Element::TabView(_)
        | Element::Collapsible { .. }
        | Element::WikidotBlockFrame { .. }
        | Element::DefinitionList(_)
        | Element::Gallery(_)
        | Element::Code(_)
        | Element::Math { .. }
        | Element::Iframe { .. }
        | Element::Html { .. } => true,
        _ => false,
    }
}

/// Materialises the paragraph chunk for an own-line opener of a format pair
/// that crossed an explicit list: a segment stamped with
/// `WIKIDOT_BLOCK_CHUNK_PREFIX_MARKER` renders as `<p><fmt>…</fmt></p>` at
/// block level (root, div/note bodies, quotes, …) and bare directly inside a
/// list item body, matching live. Runs after scope lowering, so every kept
/// pre-list segment is visible. The marker is consumed here.
fn rewrite_block_chunk_prefix<'t>(
    elements: &mut Vec<Element<'t>>,
    in_list_item: BlockChunkCtx,
) {
    for element in elements.iter_mut() {
        match element {
            Element::List { items, .. } => {
                for item in items.iter_mut() {
                    match item {
                        ListItem::Elements { elements, .. } => {
                            rewrite_block_chunk_prefix(elements, BlockChunkCtx::Item);
                        }
                        ListItem::SubList { element } => {
                            rewrite_block_chunk_prefix_element(
                                element,
                                BlockChunkCtx::Item,
                            );
                        }
                    }
                }
            }
            _ => {
                let child_ctx = if matches!(
                    element,
                    Element::Container(container)
                        if container.ctype() == ContainerType::Paragraph
                ) {
                    BlockChunkCtx::Paragraph
                } else if matches!(element, Element::Table(_)) {
                    BlockChunkCtx::Item
                } else if block_chunk_prefix_frame_resets_item(element) {
                    BlockChunkCtx::Block
                } else {
                    in_list_item
                };
                let mut visitor = |children: &mut Vec<Element<'t>>| {
                    rewrite_block_chunk_prefix(children, child_ctx);
                };
                visit_children_mut(element, &mut visitor);
            }
        }
    }
    for element in elements.iter_mut() {
        let is_marked = matches!(
            element,
            Element::Container(container)
                if container.attributes().get().contains_key(WIKIDOT_BLOCK_CHUNK_PREFIX_MARKER)
        );
        if !is_marked {
            continue;
        }
        let mut element_owned = mem::replace(element, Element::LineBreak);
        let inner = match &mut element_owned {
            Element::Container(container) => {
                container
                    .attributes_mut()
                    .remove(WIKIDOT_BLOCK_CHUNK_PREFIX_MARKER);
                element_owned
            }
            _ => unreachable!("marked segment is a container"),
        };
        match in_list_item {
            BlockChunkCtx::Item | BlockChunkCtx::Paragraph => {
                *element = inner;
            }
            BlockChunkCtx::Block => {
                // Block level: live wraps the chunk in a paragraph.
                *element = Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    vec![inner],
                    AttributeMap::new(),
                )));
            }
        }
    }
    rewrite_list_close_tail_paragraphs(elements);
}

/// Whether a tail paragraph holds nothing but breaks (and whitespace):
/// such a run renders bare after its list on live, never wrapped.
fn tail_paragraph_is_break_only(elements: &[Element<'_>]) -> bool {
    elements.iter().all(|element| match element {
        Element::LineBreak | Element::LineBreaks(_) => true,
        Element::Text(text) if text.trim().is_empty() => true,
        Element::Delayed(delayed) if delayed.is_suppression_seam() => true,
        Element::Container(container)
            if matches!(container.ctype(), ContainerType::Span | ContainerType::Size) =>
        {
            tail_paragraph_is_break_only(container.elements())
        }
        _ => false,
    })
}

/// Consume a crossed-pair tail marker carried on an explicit list. The
/// paragraph right after the list renders bare on live: a break-only run
/// unwraps as-is (its break is already in place), a content paragraph
/// unwraps with the Lead break inserted ahead. This pass covers what the
/// root loop never sees — a second list's leading chunk (the run stays
/// attached to the following list through lowering) and frame bodies
/// (which lower without the root loop's tail state). The root loop owns
/// Break tails and close-only paragraphs; those markers are only stripped
/// here. Runs after scope lowering, like the chunk-prefix rewrite above.
fn rewrite_list_close_tail_paragraphs<'t>(elements: &mut Vec<Element<'t>>) {
    let mut index = 0usize;
    while index < elements.len() {
        let crossed_pipe_row_span = match &mut elements[index] {
            Element::List { attributes, .. } => attributes
                .remove(crate::tree::WIKIDOT_LIST_PIPE_ROW_SPAN_MARKER)
                .is_some(),
            _ => false,
        };
        if crossed_pipe_row_span
            && matches!(
                elements.get(index + 1),
                Some(Element::Container(span)) if span.ctype() == ContainerType::Span
            )
        {
            elements.insert(index + 1, text!("\n"));
        }
        let tail = match &elements[index] {
            Element::List { attributes, .. } => span_list_close_tail_of(attributes),
            _ => None,
        };
        let Some(tail) = tail else {
            if let Element::List { attributes, .. } = &mut elements[index] {
                strip_span_list_close_tail_markers(attributes);
                strip_understrike_list_close_tail_markers(attributes);
                strip_format_label_list_close_tail_markers(attributes);
            }
            index += 1;
            continue;
        };
        let paragraph_at = index + 1;
        if matches!(tail, SpanListCloseTail::Blank) {
            // A blank gap then an explicit list: live drops the tail
            // entirely. The trapped break-only post-run renders as the
            // paragraph right after this list; remove it. Anything else
            // stays (the marker is still stripped below).
            let drop = matches!(
                elements.get(paragraph_at),
                Some(Element::Container(paragraph))
                    if paragraph.ctype() == ContainerType::Paragraph
                        && !paragraph.elements().is_empty()
                        && tail_paragraph_is_break_only(paragraph.elements())
            );
            let Element::List { attributes, .. } = &mut elements[index] else {
                unreachable!();
            };
            strip_span_list_close_tail_markers(attributes);
            strip_understrike_list_close_tail_markers(attributes);
            strip_format_label_list_close_tail_markers(attributes);
            if drop {
                elements.remove(paragraph_at);
            } else {
                index += 1;
            }
            continue;
        }
        if !matches!(tail, SpanListCloseTail::Bare | SpanListCloseTail::Lead) {
            let Element::List { attributes, .. } = &mut elements[index] else {
                unreachable!();
            };
            strip_span_list_close_tail_markers(attributes);
            strip_understrike_list_close_tail_markers(attributes);
            strip_format_label_list_close_tail_markers(attributes);
            index += 1;
            continue;
        }
        let consume = matches!(
            elements.get(paragraph_at),
            Some(Element::Container(paragraph))
                if paragraph.ctype() == ContainerType::Paragraph
                    && !matches!(
                        paragraph.elements(),
                        [Element::Partial(
                            PartialElement::InlineSpanClose(_)
                                | PartialElement::InlineSizeClose(_)
                        )]
                    )
        );
        if !consume {
            let Element::List { attributes, .. } = &mut elements[index] else {
                unreachable!();
            };
            strip_span_list_close_tail_markers(attributes);
            strip_understrike_list_close_tail_markers(attributes);
            strip_format_label_list_close_tail_markers(attributes);
            index += 1;
            continue;
        }
        let Element::Container(mut paragraph) =
            mem::replace(&mut elements[paragraph_at], Element::LineBreak)
        else {
            unreachable!("tail paragraph checked above");
        };
        let mut replacement = mem::take(paragraph.elements_mut());
        if matches!(tail, SpanListCloseTail::Lead)
            && !tail_paragraph_is_break_only(&replacement)
            && !matches!(replacement.first(), Some(Element::LineBreak))
        {
            replacement.insert(0, Element::LineBreak);
        }
        let replacement_len = replacement.len();
        elements.splice(paragraph_at..=paragraph_at, replacement);
        let Element::List { attributes, .. } = &mut elements[index] else {
            unreachable!();
        };
        strip_span_list_close_tail_markers(attributes);
        strip_understrike_list_close_tail_markers(attributes);
        strip_format_label_list_close_tail_markers(attributes);
        index = paragraph_at + replacement_len;
    }
}

fn rewrite_block_chunk_prefix_element<'t>(
    element: &mut Element<'t>,
    in_list_item: BlockChunkCtx,
) {
    let mut vec = vec![std::mem::replace(element, Element::LineBreak)];
    rewrite_block_chunk_prefix(&mut vec, in_list_item);
    *element = vec.pop().expect("rewrite keeps one element");
}

fn collect_valid_scope_pairs(
    elements: &[Element<'_>],
) -> (BTreeSet<usize>, BTreeMap<usize, usize>) {
    let mut ordinal = 0;
    let mut pending = PendingScopes::default();
    let mut valid = BTreeSet::new();
    collect_valid_pairs(
        elements,
        &mut ordinal,
        &mut pending,
        &mut valid,
        None,
        false,
    );
    pending.finish_weak(&mut valid);

    (valid, pending.pairs)
}

fn collect_valid_scope_pairs_with_bibliographies(
    elements: &[Element<'_>],
    bibliographies: &BibliographyList<'_>,
) -> (BTreeSet<usize>, BTreeMap<usize, usize>) {
    let mut ordinal = 0;
    let mut pending = PendingScopes::default();
    let mut valid = BTreeSet::new();
    collect_valid_pairs(
        elements,
        &mut ordinal,
        &mut pending,
        &mut valid,
        Some(bibliographies),
        false,
    );
    pending.finish_weak(&mut valid);

    (valid, pending.pairs)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScopeClass {
    Size,
    Span,
    Format(usize),
    Color,
    Anchor,
}

#[derive(Default)]
struct PendingScopes {
    sizes: VecDeque<PendingScope>,
    spans: VecDeque<PendingScope>,
    formats: [VecDeque<PendingScope>; 7],
    colors: VecDeque<PendingScope>,
    anchors: VecDeque<PendingScope>,
    active_count: usize,
    pairs: BTreeMap<usize, usize>,
    weak: Vec<WeakPair>,
}

struct WeakPair {
    class: ScopeClass,
    open: usize,
    close: usize,
}

impl PendingScopes {
    fn stack_mut(&mut self, class: ScopeClass) -> &mut VecDeque<PendingScope> {
        match class {
            ScopeClass::Size => &mut self.sizes,
            ScopeClass::Span => &mut self.spans,
            ScopeClass::Format(index) => &mut self.formats[index],
            ScopeClass::Color => &mut self.colors,
            ScopeClass::Anchor => &mut self.anchors,
        }
    }

    fn open(&mut self, class: ScopeClass, ordinal: &mut usize) {
        self.open_with_scored(class, ordinal, false);
    }

    fn open_with_scored(&mut self, class: ScopeClass, ordinal: &mut usize, scored: bool) {
        let accepted = self.active_count < MAX_ACTIVE_INLINE_SCOPES;
        if accepted {
            self.active_count += 1;
        }
        self.stack_mut(class).push_back(PendingScope {
            ordinal: *ordinal,
            accepted,
            scored,
        });
        *ordinal += 1;
    }

    fn close(
        &mut self,
        class: ScopeClass,
        ordinal: &mut usize,
        valid: &mut BTreeSet<usize>,
        synthetic: bool,
    ) {
        let close = *ordinal;
        *ordinal += 1;
        if class == ScopeClass::Size && !synthetic {
            let mut marker = None;
            for first_index in 0..self.weak.len() {
                let first = &self.weak[first_index];
                if first.class != ScopeClass::Size || first.close != first.open + 1 {
                    continue;
                }
                for (second_index, second) in self.weak.iter().enumerate() {
                    if second_index == first_index {
                        continue;
                    }
                    if second.class == ScopeClass::Size
                        && second.open == first.close + 1
                        && second.close == second.open + 1
                        && marker.is_none_or(|(_, _, open)| first.open > open)
                    {
                        marker = Some((first_index, second_index, first.open));
                    }
                }
            }
            if let Some((first_index, second_index, open)) = marker
                && self
                    .sizes
                    .back()
                    .is_none_or(|valid_open| valid_open.ordinal < open)
            {
                if first_index < second_index {
                    self.weak.remove(second_index);
                    self.weak.remove(first_index);
                } else {
                    self.weak.remove(first_index);
                    self.weak.remove(second_index);
                }
                return;
            }
        }
        let stack = self.stack_mut(class);
        let popped = if !synthetic && class == ScopeClass::Span && !stack.is_empty() {
            if let Some(index) = stack.iter().rposition(|scope| scope.scored) {
                stack.remove(index)
            } else {
                stack.pop_front()
            }
        } else if !synthetic && class == ScopeClass::Anchor && !stack.is_empty() {
            stack.pop_front()
        } else {
            stack.pop_back()
        };
        if let Some(open) = popped {
            if open.accepted {
                self.active_count -= 1;
                if synthetic {
                    self.weak.push(WeakPair {
                        class,
                        open: open.ordinal,
                        close,
                    });
                } else {
                    valid.insert(open.ordinal);
                    valid.insert(close);
                    self.pairs.insert(close, open.ordinal);
                }
            }
            return;
        }
        if !synthetic
            && let Some(index) = self.weak.iter().rposition(|weak| weak.class == class)
        {
            let weak = self.weak.remove(index);
            valid.insert(weak.open);
            valid.insert(close);
            self.pairs.insert(close, weak.open);
        }
    }

    fn finish_weak(&mut self, valid: &mut BTreeSet<usize>) {
        let weak = std::mem::take(&mut self.weak);
        let mut markers = BTreeSet::new();
        for first_index in 0..weak.len() {
            let first = &weak[first_index];
            if first.class != ScopeClass::Size || first.close != first.open + 1 {
                continue;
            }
            for (second_index, second) in weak.iter().enumerate() {
                if second_index == first_index {
                    continue;
                }
                if second.class == ScopeClass::Size
                    && second.open == first.close + 1
                    && second.close == second.open + 1
                {
                    markers.insert(first_index);
                    markers.insert(second_index);
                }
            }
        }
        for (index, weak) in weak.into_iter().enumerate() {
            if markers.contains(&index) {
                continue;
            }
            valid.insert(weak.open);
            valid.insert(weak.close);
            self.pairs.insert(weak.close, weak.open);
        }
    }

    fn abandon_delimiter_scopes(&mut self) {
        let mut abandoned = 0;
        for stack in self.formats.iter_mut() {
            abandoned += stack.drain(..).filter(|open| open.accepted).count();
        }
        abandoned += self.colors.drain(..).filter(|open| open.accepted).count();
        abandoned += self.anchors.drain(..).filter(|open| open.accepted).count();
        self.active_count -= abandoned;
    }
}

fn stopped_plain_item(elements: &[Element<'_>]) -> bool {
    elements.iter().all(|element| {
        !matches!(
            element,
            Element::List { .. }
                | Element::Table { .. }
                | Element::BibliographyBlock { .. }
                | Element::Anchor { .. }
                | Element::Partial(
                    PartialElement::InlineAnchorOpen(..)
                        | PartialElement::InlineAnchorClose(_)
                )
        ) && !is_wikidot_flow_block(element)
            && {
                let mut nested = true;
                visit_children(element, &mut |children| {
                    nested &= stopped_plain_item(children);
                });
                nested
            }
    })
}

fn stopped_container_ctype(element: &Element<'_>) -> Option<ContainerType> {
    match element {
        Element::Container(container)
            if format_kind_of(container.ctype()).is_some()
                && stopped_pre_segment(element) =>
        {
            Some(container.ctype())
        }
        _ => None,
    }
}

fn wrap_stopped_plain_items(segments: &mut [Element<'_>], ctype: ContainerType) {
    for segment in segments.iter_mut() {
        let Element::List { items, .. } = segment else {
            continue;
        };
        for item in items.iter_mut() {
            let ListItem::Elements { elements, .. } = item else {
                continue;
            };
            if stopped_plain_item(elements) {
                let inner = mem::take(elements);
                **elements = vec![Element::Container(Box::new(Container::new(
                    ctype,
                    *inner,
                    AttributeMap::new(),
                )))];
            }
        }
    }
}

fn flatten_crossing_inline_containers<'t>(elements: &mut Vec<Element<'t>>) {
    for element in elements.iter_mut() {
        let mut visit = |children: &mut Vec<Element<'t>>| {
            flatten_crossing_inline_containers(children);
        };
        visit_children_mut(element, &mut visit);
    }
    let needs_rewrite = elements.iter().any(|element| match element {
        Element::Color { .. } => true,
        Element::Container(container) => {
            format_fosters_into_explicit_list(container.ctype())
                || format_kind_of(container.ctype()).is_some()
        }
        _ => false,
    });
    if !needs_rewrite {
        return;
    }
    let mut output = Vec::with_capacity(elements.len());
    for mut element in mem::take(elements) {
        let stopped_ctype = stopped_container_ctype(&element);
        if let Some(mut replacement) = foster_sole_explicit_list(&mut element) {
            if let Some(ctype) = stopped_ctype
                && anchor_scope_dead_by_foster(&output)
            {
                wrap_stopped_plain_items(&mut replacement, ctype);
            }
            output.extend(replacement);
            continue;
        }
        if let Some(mut replacement) = format_explicit_list_segments(&mut element) {
            if let Some(ctype) = stopped_ctype
                && anchor_scope_dead_by_foster(&output)
            {
                wrap_stopped_plain_items(&mut replacement, ctype);
            }
            output.extend(replacement);
            continue;
        }
        if let Some(kind) = format_kind_literalised_around_flow_block(&element)
            && let Element::Container(container) = &mut element
        {
            let children = mem::take(container.elements_mut());
            // Live wraps a rejected literal marker run at line/block start in a
            // paragraph (item 84a, harvest-markwrap). The open marker becomes a
            // paragraph; the close marker stays bare (it follows the fostered
            // block tail). Strikethrough's `--` renders as an em dash in live
            // Wikidot text; emit the typographed form so the wrapped marker
            // matches.
            let open_text = match kind {
                InlineFormatKind::Strikethrough => "—",
                _ => kind.open_marker(),
            };
            let close_text = match kind {
                InlineFormatKind::Strikethrough => "—",
                _ => kind.close_marker(),
            };
            output.push(Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                vec![Element::Text(Cow::Borrowed(open_text))],
                AttributeMap::new(),
            ))));
            output.extend(children);
            output.push(Element::Text(Cow::Borrowed(close_text)));
            continue;
        }
        if !container_flattens(&element) {
            output.push(element);
            continue;
        }
        match &mut element {
            Element::Container(container) => {
                let kind = format_kind_of(container.ctype())
                    .expect("flatten candidate has a format kind");
                let children = mem::take(container.elements_mut());
                if kind == InlineFormatKind::Bold && is_lone_empty_anchor_open(&children)
                {
                    output.extend(children);
                } else {
                    output.push(Element::Partial(PartialElement::InlineFormatOpen(kind)));
                    output.extend(children);
                    output
                        .push(Element::Partial(PartialElement::InlineFormatClose(kind)));
                }
            }
            Element::Color(color) => {
                let ColorElement {
                    color,
                    background,
                    elements: children,
                    ..
                } = color.as_mut();
                output.push(Element::Partial(PartialElement::InlineColorOpen(
                    Box::new(color.clone()),
                    *background,
                )));
                output.extend(mem::take(children));
                output.push(Element::Partial(PartialElement::InlineColorClose));
            }
            _ => unreachable!("flatten candidate checked above"),
        }
    }
    *elements = output;
}

pub(crate) fn is_wikidot_flow_block(element: &Element<'_>) -> bool {
    match element {
        Element::Container(container) => matches!(
            container.ctype(),
            ContainerType::Div | ContainerType::Note | ContainerType::Align(_)
        ),
        Element::Collapsible { .. }
        | Element::TabView(_)
        | Element::WikidotBlockFrame { .. } => true,
        Element::Partial(
            PartialElement::WikidotBlockOpen(_) | PartialElement::WikidotBlockClose(_),
        ) => true,
        _ => false,
    }
}

fn is_scope_close_partial(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Partial(
            PartialElement::InlineSpanClose(_) | PartialElement::InlineSizeClose(_)
        )
    )
}

/// Whether a root paragraph carries a span/size scope close: a blank line
/// before the close wraps it in its own paragraph (ownline closes stay
/// bare), so in a post-list tail position this evidences a blank-separated
/// tail (sptail).
fn paragraph_has_scope_close(container: &Container<'_>) -> bool {
    container.elements().iter().any(is_scope_close_partial)
}

fn output_ends_with_explicit_list(output: &[Element<'_>]) -> bool {
    matches!(
        output.last(),
        Some(Element::List {
            wikidot_explicit_block: true,
            ..
        })
    )
}

/// Whether the pending tail run carries renderable content (sptail): breaks
/// and whitespace-only text do not count, so an empty tail before a blank
/// keeps the legacy path. Bare partials count as content here; a run holding
/// a scope close is excluded separately by the callers.
fn pending_tail_has_content(pending: &[Element<'_>]) -> bool {
    pending.iter().any(|element| match element {
        Element::LineBreak | Element::LineBreaks(_) => false,
        Element::Text(text) => !text.trim().is_empty(),
        _ => true,
    })
}

#[derive(Default)]
struct PendingTailScan {
    has_content: bool,
    has_tail_prose: bool,
    has_visible_size_content: bool,
    has_scope_close: bool,
}

/// Keep a post-list blank-line break inside the tail scope (sptail): the
/// blank line contributes one break beyond the tail's own trailing break.
/// Only fires on a span/size tail container (the caller gates the position);
/// anything else is left untouched.
fn push_post_list_blank_break(output: &mut Vec<Element<'_>>) {
    let Some(Element::Container(tail)) = output.last_mut() else {
        return;
    };
    if !matches!(tail.ctype(), ContainerType::Span | ContainerType::Size) {
        return;
    }
    if !scope_tail_ends_with_break(tail.elements()) {
        tail.elements_mut().push(Element::LineBreak);
    }
    tail.elements_mut().push(Element::LineBreak);
}

fn strip_crossed_close_tail_leading_space(tail: &mut Container<'_>) {
    let mut drop_elements = 0usize;
    let mut trim_first = 0usize;
    let mut found_content = false;
    for element in tail.elements().iter() {
        match element {
            Element::Text(text) => {
                let rest = text.trim_start_matches([' ', '\t']);
                if rest.is_empty() {
                    drop_elements += 1;
                } else {
                    trim_first = text.len() - rest.len();
                    found_content = true;
                    break;
                }
            }
            _ => {
                found_content = true;
                break;
            }
        }
    }
    if !found_content {
        return;
    }
    let elements = tail.elements_mut();
    elements.drain(..drop_elements);
    if trim_first > 0
        && let Some(Element::Text(text)) = elements.first_mut()
    {
        let rest = text[trim_first..].to_owned();
        *text = Cow::Owned(rest);
    }
}

fn crossed_list_is_poisoned(element: &Element<'_>) -> bool {
    if subtree_contains_native_list(element) {
        return true;
    }
    let Element::Container(container) = element else {
        return false;
    };
    container.elements().iter().any(|child| {
        matches!(
            child,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        ) && (subtree_contains_flow_block(child)
            || subtree_contains_blank_line_item(child)
            || subtree_contains_early_pairing_block(child))
    })
}

fn wrap_explicit_list_items(list: &mut Element<'_>, ctype: ContainerType) {
    let Element::List { items, .. } = list else {
        return;
    };
    for item in items.iter_mut() {
        match item {
            ListItem::Elements { elements, .. } => {
                let inner = mem::take(elements);
                elements.push(Element::Container(Box::new(Container::new(
                    ctype,
                    *inner,
                    AttributeMap::new(),
                ))));
            }
            ListItem::SubList { element } => wrap_explicit_list_items(element, ctype),
        }
    }
}

fn subtree_contains_footnote(element: &Element<'_>) -> bool {
    if matches!(element, Element::Footnote(_)) {
        return true;
    }
    let mut found = false;
    visit_children(element, &mut |children| {
        for child in children {
            if !found && subtree_contains_footnote(child) {
                found = true;
            }
        }
    });
    found
}

pub(crate) fn subtree_contains_native_list(element: &Element<'_>) -> bool {
    if matches!(
        element,
        Element::List {
            wikidot_explicit_block: false,
            ..
        }
    ) {
        return true;
    }
    let mut found = false;
    visit_children(element, &mut |children| {
        for child in children {
            if !found && subtree_contains_native_list(child) {
                found = true;
            }
        }
    });
    found
}

/// Whether any explicit-list item in the subtree carries the blank-line mark
/// recorded by the list rule: live's stage-1 inline pairing stops at the
/// item-body paragraph break, so a format pair crossing the list is rejected.
pub(crate) fn subtree_contains_blank_line_item(element: &Element<'_>) -> bool {
    match element {
        Element::List { items, .. } => items.iter().any(|item| match item {
            ListItem::Elements {
                attributes,
                elements,
            } => {
                attributes
                    .get()
                    .contains_key(WIKIDOT_LIST_ITEM_BLANK_LINE_MARKER)
                    || elements.iter().any(subtree_contains_blank_line_item)
            }
            ListItem::SubList { element } => subtree_contains_blank_line_item(element),
        }),
        _ => {
            let mut found = false;
            visit_children(element, &mut |children| {
                for child in children {
                    if !found && subtree_contains_blank_line_item(child) {
                        found = true;
                    }
                }
            });
            found
        }
    }
}

pub(crate) fn subtree_contains_early_pairing_block(element: &Element<'_>) -> bool {
    if matches!(element, Element::HorizontalRule) {
        return true;
    }
    if let Element::Container(container) = element
        && matches!(
            container.ctype(),
            ContainerType::Blockquote | ContainerType::Header(_)
        )
    {
        return true;
    }
    let mut found = false;
    visit_children(element, &mut |children| {
        for child in children {
            if !found && subtree_contains_early_pairing_block(child) {
                found = true;
            }
        }
    });
    found
}

/// Whether the subtree holds a native list nested inside a blockquote (the
/// quoted-native poison: live keeps a rejected crossed pair's pre-list run
/// bare, unlike a native list directly in an item).
pub(crate) fn subtree_contains_quoted_native_list(element: &Element<'_>) -> bool {
    fn quote_holds_native(element: &Element<'_>) -> bool {
        if matches!(
            element,
            Element::List {
                wikidot_explicit_block: false,
                ..
            }
        ) {
            return true;
        }
        let mut found = false;
        visit_children(element, &mut |children| {
            for child in children {
                if !found && quote_holds_native(child) {
                    found = true;
                }
            }
        });
        found
    }
    if let Element::Container(container) = element
        && container.ctype() == ContainerType::Blockquote
        && quote_holds_native(element)
    {
        return true;
    }
    let mut found = false;
    visit_children(element, &mut |children| {
        for child in children {
            if !found && subtree_contains_quoted_native_list(child) {
                found = true;
            }
        }
    });
    found
}

pub(crate) fn subtree_contains_explicit_list(element: &Element<'_>) -> bool {
    if matches!(
        element,
        Element::List {
            wikidot_explicit_block: true,
            ..
        }
    ) {
        return true;
    }
    let mut found = false;
    visit_children(element, &mut |children| {
        for child in children {
            if !found && subtree_contains_explicit_list(child) {
                found = true;
            }
        }
    });
    found
}

pub(crate) fn post_list_subtree_has_content(elements: &[Element<'_>]) -> bool {
    fn subtree_has_content(element: &Element<'_>) -> bool {
        match element {
            Element::LineBreak | Element::LineBreaks(_) => false,
            Element::Text(text) => !text.trim().is_empty(),
            Element::List { .. } => true,
            _ => true,
        }
    }
    let mut saw_list = false;
    for element in elements {
        if saw_list && subtree_has_content(element) {
            return true;
        }
        if matches!(
            element,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        ) {
            saw_list = true;
            continue;
        }
        if let Element::Container(container) = element
            && post_list_subtree_has_content(container.elements())
        {
            return true;
        }
    }
    false
}

/// Whether an explicit list's items carry an inline span/size scope close
/// partial: a scope that opened before the list closed inside it (the
/// rejected-pair / inverse-tail family, item 84(e)). The rejected pair's
/// tail chunk after such a list drops the separator break; unrelated
/// post-list followers keep theirs.
fn list_items_close_inline_scope(element: &Element<'_>) -> bool {
    fn walk(element: &Element<'_>) -> bool {
        if matches!(
            element,
            Element::Partial(
                PartialElement::InlineSpanClose(_) | PartialElement::InlineSizeClose(_)
            )
        ) {
            return true;
        }
        let mut found = false;
        visit_children(element, &mut |children| {
            for child in children {
                if !found && walk(child) {
                    found = true;
                }
            }
        });
        found
    }
    let Element::List { items, .. } = element else {
        return false;
    };
    items.iter().any(|item| match item {
        ListItem::Elements { elements, .. } => elements.iter().any(walk),
        ListItem::SubList { element } => walk(element),
    })
}

/// Whether the subtree contains a Table element at any depth. A table
/// foster (an unclosed table whose cell content leaks out) keeps live's
/// inline flow alive for the chunk that follows it (item 84(b)).
fn subtree_contains_table(element: &Element<'_>) -> bool {
    if matches!(element, Element::Table(_)) {
        return true;
    }
    let mut found = false;
    visit_children(element, &mut |children| {
        for child in children {
            if !found && subtree_contains_table(child) {
                found = true;
            }
        }
    });
    found
}

/// Whether the subtree contains a flow block: a div/note/align container,
/// collapsible, tabview, wikidot block frame or block open/close partial
/// (see `is_wikidot_flow_block`), or a table/math block. `Element::Code`
/// is deliberately absent: live forms the format pair across an explicit
/// list whose item holds a code block (it segments instead of rejecting).
pub(crate) fn subtree_contains_flow_block(element: &Element<'_>) -> bool {
    if matches!(element, Element::Math { .. } | Element::Table(_))
        || is_wikidot_flow_block(element)
    {
        return true;
    }
    let mut found = false;
    visit_children(element, &mut |children| {
        for child in children {
            if !found && subtree_contains_flow_block(child) {
                found = true;
            }
        }
    });
    found
}

enum PreListFlowBlock {
    /// An align block: live p-wraps the pre-list run unconditionally.
    Align,
    /// A blockquote block: live p-wraps the pre-list run when the blockquote
    /// live (quoted-plain residual family).
    BlockquoteVisible(bool),
    Math,
    /// Any other flow block: live p-wraps only when visible inline content
    /// (text) precedes it in the same item.
    Other,
    /// A table/tabview: live never p-wraps the pre-list run for them,
    /// regardless of preceding text.
    Table,
}

impl PreListFlowBlock {
    fn verdict(&self, seen_inline: bool, has_inline_scope: bool) -> bool {
        match self {
            PreListFlowBlock::Align => true,
            PreListFlowBlock::BlockquoteVisible(visible) => *visible && seen_inline,
            PreListFlowBlock::Math => seen_inline && has_inline_scope,
            PreListFlowBlock::Other => seen_inline,
            PreListFlowBlock::Table => false,
        }
    }
}

fn pre_list_flow_block(element: &Element<'_>) -> Option<PreListFlowBlock> {
    match element {
        Element::Table(_) | Element::TabView(_) => Some(PreListFlowBlock::Table),
        Element::Math { .. } => Some(PreListFlowBlock::Math),
        Element::WikidotBlockFrame { .. }
        | Element::Collapsible { .. }
        | Element::HorizontalRule => Some(PreListFlowBlock::Other),
        Element::List {
            wikidot_explicit_block: false,
            ..
        } => Some(PreListFlowBlock::Other),
        Element::Partial(
            PartialElement::WikidotBlockOpen(_) | PartialElement::WikidotBlockClose(_),
        ) => Some(PreListFlowBlock::Other),
        Element::Container(container) => match container.ctype() {
            ContainerType::Align(_) => Some(PreListFlowBlock::Align),
            ContainerType::Blockquote => Some(PreListFlowBlock::BlockquoteVisible(
                container_subtree_has_visible_content(container.elements()),
            )),
            // A heading line is consumed by an early rule on live, so it stops
            // a crossed pair's inline pairing exactly like a flow block; it
            // p-wraps the pre-list run when visible text precedes it.
            ContainerType::Header(_) => Some(PreListFlowBlock::Other),
            ContainerType::Div | ContainerType::Note => Some(PreListFlowBlock::Other),
            _ => None,
        },
        _ => None,
    }
}

fn element_has_visible_content(element: &Element<'_>) -> bool {
    match element {
        Element::LineBreak | Element::LineBreaks(_) => false,
        Element::Text(text) => !text.trim().is_empty(),
        Element::Container(container) => {
            container.elements().iter().any(element_has_visible_content)
        }
        Element::Anchor { elements, .. } => {
            elements.iter().any(element_has_visible_content)
        }
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            elements.iter().any(element_has_visible_content)
        }
        Element::Collapsible(collapsible) => {
            collapsible.elements.iter().any(element_has_visible_content)
        }
        Element::WikidotBlockFrame(frame) => {
            frame.children.iter().any(element_has_visible_content)
        }
        Element::List { items, .. } => items.iter().any(|item| match item {
            ListItem::Elements { elements, .. } => {
                elements.iter().any(element_has_visible_content)
            }
            ListItem::SubList { element } => element_has_visible_content(element),
        }),
        _ => true,
    }
}

/// Whether the subtree carries any visible content: a non-blank text run or
/// any other non-break element. A blockquote wrapping only breaks and empty
/// blocks stays bare on live (and its list is dropped there); one with
/// content p-wraps the pre-list run.
fn container_subtree_has_visible_content(elements: &[Element<'_>]) -> bool {
    elements.iter().any(element_has_visible_content)
}

fn first_flow_block_verdict(
    element: &Element<'_>,
    seen_inline: &mut bool,
    has_inline_scope: bool,
) -> Option<bool> {
    if let Some(block) = pre_list_flow_block(element) {
        return Some(block.verdict(*seen_inline, has_inline_scope));
    }
    match element {
        Element::LineBreak | Element::LineBreaks(_) => {}
        Element::Text(text) => {
            if !text.trim().is_empty() {
                *seen_inline = true;
            }
        }
        _ => {
            let mut verdict = None;
            visit_children(element, &mut |children| {
                for child in children {
                    if verdict.is_none()
                        && let Some(result) =
                            first_flow_block_verdict(child, seen_inline, has_inline_scope)
                    {
                        verdict = Some(result);
                    }
                }
            });
            return verdict;
        }
    }
    None
}

fn item_pre_list_head_wraps(elements: &[Element<'_>], has_inline_scope: bool) -> bool {
    let mut seen_inline = false;
    for element in elements {
        if let Some(verdict) =
            first_flow_block_verdict(element, &mut seen_inline, has_inline_scope)
        {
            return verdict;
        }
    }
    false
}

fn code_or_math_stop_verdict(
    element: &Element<'_>,
    seen_inline: &mut bool,
) -> Option<bool> {
    match element {
        Element::Code(_) | Element::Math { .. } => Some(*seen_inline),
        _ if pre_list_flow_block(element).is_some() => Some(false),
        Element::LineBreak | Element::LineBreaks(_) => None,
        Element::Text(text) => {
            if !text.trim().is_empty() {
                *seen_inline = true;
            }
            None
        }
        _ => {
            let mut verdict = None;
            visit_children(element, &mut |children| {
                for child in children {
                    if verdict.is_none()
                        && let Some(result) =
                            code_or_math_stop_verdict(child, seen_inline)
                    {
                        verdict = Some(result);
                    }
                }
            });
            verdict
        }
    }
}

fn item_text_precedes_code_or_math(elements: &[Element<'_>]) -> bool {
    let mut seen_inline = false;
    for element in elements {
        if let Some(verdict) = code_or_math_stop_verdict(element, &mut seen_inline) {
            return verdict;
        }
    }
    false
}

/// Whether live wraps the pre-list run of a crossed, rejected format pair
/// in a paragraph: an item either opens with an align flow block, opens an
/// inline-visible run before its first flow block, or opens a blockquote
/// carrying visible content. A leading table/tabview keeps the run bare,
/// and so does any item whose first block is not one of those shapes (the
/// native-list poison keeps the current bare behavior).
fn crossed_pre_list_head_should_wrap(list: &Element<'_>, has_inline_scope: bool) -> bool {
    let Element::List {
        items,
        wikidot_explicit_block: true,
        ..
    } = list
    else {
        return false;
    };
    // A blank line inside an item is itself an early pairing stop; live
    // p-wraps the pre-list run whenever an item opens with visible inline
    // text (the blank line stands where the item's first flow block would).
    if subtree_contains_blank_line_item(list)
        && items.iter().any(|item| match item {
            ListItem::Elements { elements, .. } => {
                items_opens_with_visible_text(elements)
            }
            ListItem::SubList { element } => {
                items_opens_with_visible_text(std::slice::from_ref(element))
            }
        })
    {
        return true;
    }
    if items.iter().any(|item| match item {
        ListItem::Elements { elements, .. } => item_text_precedes_code_or_math(elements),
        ListItem::SubList { .. } => false,
    }) {
        return true;
    }
    items.iter().any(|item| match item {
        ListItem::Elements { elements, .. } => {
            item_pre_list_head_wraps(elements, has_inline_scope)
        }
        ListItem::SubList { element } => {
            item_pre_list_head_wraps(std::slice::from_ref(element), has_inline_scope)
        }
    })
}

fn items_opens_with_visible_text(elements: &[Element<'_>]) -> bool {
    elements
        .iter()
        .find(|element| !matches!(element, Element::LineBreak | Element::LineBreaks(_)))
        .is_some_and(
            |element| matches!(element, Element::Text(text) if !text.trim().is_empty()),
        )
}

fn subtree_has_break(element: &Element<'_>) -> bool {
    if matches!(element, Element::LineBreak | Element::LineBreaks(_)) {
        return true;
    }
    let mut found = false;
    visit_children(element, &mut |children| {
        for child in children {
            if !found && subtree_has_break(child) {
                found = true;
            }
        }
    });
    found
}

fn subtree_has_attach_block(element: &Element<'_>) -> bool {
    if matches!(
        element,
        Element::Container(container)
            if matches!(container.ctype(), ContainerType::Align(_) | ContainerType::Div)
    ) {
        return true;
    }
    let mut found = false;
    visit_children(element, &mut |children| {
        for child in children {
            if !found && subtree_has_attach_block(child) {
                found = true;
            }
        }
    });
    found
}

/// Whether the just-closed explicit list takes a following closer chunk
/// onto itself on live (the chunk's separator break is dropped): probed for
/// items carrying align/div flow blocks (item 92 grid `muse-probe-fw92-*`,
/// plus the 84(e) div shape). Plain-item lists keep the break (the
/// `native-list-item-literalises-crossed-bold` pin), as do blockquote-led
/// lists (the `literalised-post-list-breaks-collapse` pin drops through its
/// own break-free path).
fn list_tail_attaches(list: &Element<'_>) -> bool {
    let Element::List {
        items,
        wikidot_explicit_block: true,
        ..
    } = list
    else {
        return false;
    };
    items.iter().any(|item| match item {
        ListItem::Elements { elements, .. } => {
            elements.iter().any(subtree_has_attach_block)
        }
        ListItem::SubList { element } => subtree_has_attach_block(element),
    })
}

/// Whether a pending run flushed right after an explicit list is a rejected
/// bold pair's closer chunk: it opens with the separator break and carries
/// the `**` closer as bare marker text — first, or after one text run
/// (`y**`). A marker-first chunk with a later break is blank-line-separated
/// and keeps its break on live (`span-table-cross-align-blanksep`); so does
/// a text-first chunk across a blank separation, hence the blank guard on
/// that arm too. Restricted to bold: the other formats' twins are unprobed.
fn pending_is_attached_bold_tail(sequence: &[Element<'_>]) -> bool {
    if !matches!(sequence.first(), Some(Element::LineBreak)) {
        return false;
    }
    match sequence.get(1) {
        Some(Element::Text(marker)) if marker.as_ref() == "**" => {
            !sequence[2..].iter().any(subtree_has_break)
        }
        Some(Element::Text(first)) if !format_open_marker(first.as_ref()) => {
            matches!(sequence.get(2), Some(Element::Text(marker)) if marker.as_ref() == "**")
                && !chunk_has_blank_break(sequence)
        }
        _ => false,
    }
}

/// Whether the chunk holds a blank-line separation (a multi-break element
/// or two adjacent breaks); live keeps the closer chunk's break then.
fn chunk_has_blank_break(sequence: &[Element<'_>]) -> bool {
    let mut previous_break = false;
    for element in sequence {
        match element {
            Element::LineBreaks(_) => return true,
            Element::LineBreak => {
                if previous_break {
                    return true;
                }
                previous_break = true;
            }
            _ => previous_break = false,
        }
    }
    false
}

/// Whether a span/size scope opens before an explicit list in `elements`
/// and closes after it (the strong-x shape: the scope is a child of the
/// format pair being segmented, so live nests it inside the format in the
/// list items).
pub(crate) fn label_scope_straddles_list(elements: &[Element<'_>]) -> bool {
    let mut span_open = false;
    let mut size_open = false;
    let mut span_crossed_list = false;
    let mut size_crossed_list = false;
    for element in elements {
        match element {
            Element::Partial(PartialElement::InlineSpanOpen(..)) => span_open = true,
            Element::Partial(PartialElement::InlineSpanClose(_)) => {
                if span_crossed_list {
                    return true;
                }
                span_open = false;
            }
            Element::Partial(PartialElement::InlineSizeOpen(..)) => size_open = true,
            Element::Partial(PartialElement::InlineSizeClose(_)) => {
                if size_crossed_list {
                    return true;
                }
                size_open = false;
            }
            Element::List {
                wikidot_explicit_block: true,
                ..
            } => {
                if span_open {
                    span_crossed_list = true;
                }
                if size_open {
                    size_crossed_list = true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Whether live paragraph-wraps the own-line leading chunk before a crossed
/// explicit list (the marker own-line pre-list chunk). Live wraps it for
/// items whose first content is inline text (visible or break-only), for a
/// leading blockquote, and in the CK61-pinned own-line opener shapes; an
/// item whose first content is a code block keeps the chunk bare (like a
/// leading bare div/math/table first block, the pair forms only when the
/// item has inline content before it). The marker is consumed by
/// `rewrite_block_chunk_prefix`.
fn formed_chunk_wraps(list: &Element<'_>) -> bool {
    let Element::List { items, .. } = list else {
        return true;
    };
    for item in items.iter() {
        let first = match item {
            ListItem::Elements { elements, .. } => elements.iter().find(|element| {
                !matches!(element, Element::LineBreak | Element::LineBreaks(_))
            }),
            ListItem::SubList { element } => Some(element.as_ref()),
        };
        let Some(first) = first else {
            continue;
        };
        if matches!(first, Element::Code(_)) {
            // The item opens with a code block: live keeps the pre-list
            // chunk bare.
            return false;
        }
        return true;
    }
    true
}

fn strip_leading_breaks<'t>(run: &mut Vec<Element<'t>>) {
    while matches!(
        run.first(),
        Some(Element::LineBreak | Element::LineBreaks(_))
    ) {
        run.remove(0);
    }
}

fn keep_single_leading_break(run: &mut Vec<Element<'_>>) {
    while matches!(
        run.first(),
        Some(Element::LineBreak | Element::LineBreaks(_))
    ) && matches!(
        run.get(1),
        Some(Element::LineBreak | Element::LineBreaks(_))
    ) {
        run.remove(0);
    }
    if !run.is_empty()
        && !matches!(
            run.first(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        )
    {
        run.insert(0, Element::LineBreak);
    }
}

/// Drop the leading break(s) of the run that follows each direct explicit
/// list in a rejected crossed pair's body: live attaches the post-list text
/// to the list (`</ul>c**`), never `</ul><br>c**`. A blank line cannot sit
/// there (it would have stopped the pair's collection), so only the single
/// source newline is removed.
fn trim_post_list_leading_breaks<'t>(children: Vec<Element<'t>>) -> Vec<Element<'t>> {
    let mut output = Vec::with_capacity(children.len());
    let mut iter = children.into_iter().peekable();
    while let Some(element) = iter.next() {
        let is_list = matches!(
            &element,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        );
        if is_list && !list_tail_attaches(&element) {
            while matches!(
                iter.peek(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            ) {
                iter.next();
            }
        }
        output.push(element);
    }
    output
}

fn container_flattens(element: &Element<'_>) -> bool {
    let candidate = match element {
        Element::Container(container) => format_kind_of(container.ctype()).is_some(),
        Element::Color { .. } => true,
        _ => false,
    };
    candidate
        && contains_inline_scope_control(element)
        && !inline_scope_controls_are_self_contained(element)
}

#[derive(Default)]
struct SequenceEffects {
    scored_span_opened_at_start: bool,
    scored_anchor_opened_at_start: bool,
    scored_span_closed: bool,
    scored_span_closed_at_start: bool,
    scored_span_closed_anywhere: bool,
    scored_span_content_after: bool,
    scored_span_at_end: bool,
    plain_span_closed_at_end: bool,
    scored_inner_anchor_closed: bool,
    scored_inner_anchor_content_after: bool,
    scored_inner_anchor_join_at_end: bool,
    saw_empty_inline_owner: bool,
}

struct ParagraphGroup<'t> {
    wrapped: bool,
    attributes: AttributeMap<'t>,
    elements: Vec<Element<'t>>,
    ends_with_scored_span: bool,
    ends_with_plain_span_close: bool,
    /// The group is terminated by an advanced table, whose rule inserts a
    /// blank line in front of itself, so the run is wrapped the way live's
    /// Paragraph rule wraps a chunk that has a blank line after it.
    ends_at_advanced_table: bool,
}

fn post_span_ends_with_literal_color_close(output: &[Element<'_>]) -> bool {
    matches!(output.last(), Some(Element::Container(container))
        if matches!(
            container.ctype(),
            ContainerType::Span | ContainerType::Size
        ) && matches!(container.elements().last(), Some(Element::Text(text)) if text.as_ref() == "##"))
}

fn split_lists_out_of_paragraphs(elements: &mut Vec<Element<'_>>) {
    for element in elements.iter_mut() {
        visit_children_mut(element, &mut split_lists_out_of_paragraphs);
    }
    let mut index = 0;
    while index < elements.len() {
        let splits = match &elements[index] {
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
                    && container.elements().iter().any(|child| {
                        matches!(
                            child,
                            Element::List {
                                wikidot_explicit_block: true,
                                ..
                            }
                        )
                    }) =>
            {
                let mut taken = mem::replace(&mut elements[index], Element::LineBreak);
                let children = match &mut taken {
                    Element::Container(container) => mem::take(container.elements_mut()),
                    _ => unreachable!("paragraph checked above"),
                };
                let mut replacement = Vec::new();
                let mut run = Vec::new();
                for child in children {
                    if matches!(
                        child,
                        Element::List {
                            wikidot_explicit_block: true,
                            ..
                        }
                    ) {
                        if !run.is_empty() {
                            replacement.push(Element::Container(Box::new(
                                Container::new(
                                    ContainerType::Paragraph,
                                    mem::take(&mut run),
                                    AttributeMap::new(),
                                ),
                            )));
                        }
                        replacement.push(child);
                    } else {
                        run.push(child);
                    }
                }
                replacement.extend(run);
                Some(replacement)
            }
            _ => None,
        };
        if let Some(replacement) = splits {
            let width = replacement.len();
            elements.splice(index..=index, replacement);
            index += width;
        } else {
            index += 1;
        }
    }
}

struct RootSequenceState<'t> {
    output: Vec<Element<'t>>,
    paragraph_group: Option<ParagraphGroup<'t>>,
    previous_scored_close: bool,
    bare_scored_span_close_after_list: bool,
    trim_break_after_scored_anchor_div: bool,
    previous_heading_collapsible_tail: bool,
    previous_was_aligned_image: bool,
    pending: Vec<Element<'t>>,
    list_close_tail: Option<SpanListCloseTail>,
    understrike_list_close_tail: Option<SpanListCloseTail>,
    label_list_close_tail: Option<SpanListCloseTail>,
    scope_closed_in_last_list: bool,
    stopped_tail_blank: bool,
    span_blank_armed: bool,
    has_footnotes: bool,
}

struct PendingFlushEvidence {
    pending_had_content: bool,
    pending_has_no_scope_close: bool,
    pending_trailing_blank: bool,
    post_list_position: bool,
    tail_scope_open: bool,
    loose_split_paragraph: bool,
    flushed: bool,
}

fn apply_second_list_sptail_gates<'t>(
    state: &mut RootSequenceState<'t>,
    active: &mut ActiveScopes<'t>,
    element: &Element<'t>,
    ev: &PendingFlushEvidence,
) {
    if ev.pending_had_content
        && matches!(
            element,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        )
        && state
            .output
            .last()
            .is_some_and(|tail| !is_block_boundary(tail))
    {
        if state.understrike_list_close_tail == Some(SpanListCloseTail::Fold)
            || (state.understrike_list_close_tail.is_none() && state.stopped_tail_blank)
        {
            active.retire_span_scopes();
            active.retire_size_scopes();
            active.drop_anchor_scopes();
            if !state.stopped_tail_blank {
                state.output.push(Element::LineBreak);
            }
        } else if state.span_blank_armed && ev.tail_scope_open && ev.post_list_position {
            push_post_list_blank_break(&mut state.output);
            state.span_blank_armed = false;
        } else if state.list_close_tail.is_none()
            && state.understrike_list_close_tail.is_none()
            && state.label_list_close_tail.is_none()
            && !state.span_blank_armed
            && ev.pending_trailing_blank
            && ev.tail_scope_open
            && ev.post_list_position
        {
            push_post_list_blank_break(&mut state.output);
        }
    }
}

fn spanning_anchor_for_paragraph<'t>(
    active: &ActiveScopes<'t>,
    elements: &[Element<'t>],
) -> Option<(usize, ScopeWrapper<'t>)> {
    let position = active.anchor_position()?;
    if active.scope_is_scored(position) {
        return None;
    }
    let scope = &active.scopes[position];
    if elements.iter().any(|element| {
        matches!(
            element,
            Element::Partial(
                PartialElement::InlineAnchorOpen(..)
                    | PartialElement::InlineAnchorClose(_)
            )
        )
    }) {
        return None;
    }
    Some((scope.origin, scope.wrapper.clone()))
}

#[allow(clippy::too_many_arguments)]
fn lower_root_paragraph_element<'t>(
    state: &mut RootSequenceState<'t>,
    container: &mut Container<'t>,
    next_element: Option<&Element<'t>>,
    ev: &PendingFlushEvidence,
    valid: &BTreeSet<usize>,
    ordinal: &mut usize,
    active: &mut ActiveScopes<'t>,
    trim_next_break: &mut bool,
    bib: &mut Option<BibliographyLowering<'_, 't>>,
) {
    if !ev.flushed
        && let Some(pos) = active.active_tail
        && active.scopes[pos].loose.post_center_segment
        && !active.scopes[pos].loose.post_center_has_inline_content
    {
        active.scopes[pos].loose.post_center_segment = false;
    }
    state.scope_closed_in_last_list = false;
    if state.paragraph_group.is_none() || !state.previous_scored_close {
        active.sync_chain_to_istack();
    }
    if state.paragraph_group.is_none()
        && let Some(position) = active.anchor_position()
        && !active.scope_is_pending(position)
    {
        let dying: Vec<usize> = {
            let positions = active.active_positions();
            let index = positions
                .iter()
                .position(|entry| *entry == position)
                .unwrap_or(positions.len());
            positions[index..].to_vec()
        };
        if dying.iter().any(|entry| !active.scope_materialized(*entry)) {
            state.output.append(&mut active.copies_from(position));
        } else if active.scored_anchor_after_list_position == Some(position)
            && matches!(
                container.elements().first(),
                Some(Element::Partial(PartialElement::InlineAnchorOpen(..)))
            )
            && let Some(Element::Anchor { elements, .. }) = state.output.last_mut()
            && !elements.is_empty()
        {
            elements.push(Element::LineBreak);
            elements.push(Element::LineBreak);
        }
        if active.scored_anchor_after_list_position == Some(position) {
            active.scored_anchor_after_list_position = None;
        }
        active.kill_from(position);
    }
    let mut paragraph_attributes = container.attributes().clone();
    let collapsible_heading_tail = paragraph_attributes
        .remove(crate::tree::WIKIDOT_HEADING_COLLAPSIBLE_TAIL_MARKER)
        .is_some();
    let collapsible_heading_tail_paragraph = paragraph_attributes
        .remove(crate::tree::WIKIDOT_HEADING_COLLAPSIBLE_TAIL_PARAGRAPH_MARKER)
        .is_some();
    let collapsible_heading_body = paragraph_attributes
        .remove(crate::tree::WIKIDOT_HEADING_COLLAPSIBLE_BODY_MARKER)
        .is_some()
        || collapsible_heading_tail_paragraph;
    let heading_line_ended = paragraph_attributes
        .remove(crate::tree::WIKIDOT_HEADING_COLLAPSIBLE_LINE_END_MARKER)
        .is_some();
    let empty_footnote_tail_bare = paragraph_attributes
        .remove(WIKIDOT_EMPTY_FOOTNOTE_TAIL_BARE_MARKER)
        .is_some();
    if active.heading.wrapper_dying {
        active.heading.wrapper_dying = false;
        if let Some(wrapper) = active.heading.wrapper.take() {
            active.kill_scope(wrapper);
        }
    }
    if state.previous_heading_collapsible_tail
        && !collapsible_heading_tail
        && !collapsible_heading_tail_paragraph
        && let Some(wrapper) = active.heading.wrapper.take()
    {
        active.kill_scope(wrapper);
    }
    let span_tail = state.list_close_tail.take();
    if matches!(span_tail, Some(SpanListCloseTail::Break)) {
        while matches!(container.elements().first(), Some(Element::LineBreak)) {
            container.elements_mut().remove(0);
        }
    }
    let close_only_paragraph = matches!(
        container.elements(),
        [Element::Partial(
            PartialElement::InlineSpanClose(_) | PartialElement::InlineSizeClose(_)
        )]
    );
    let close_led_paragraph = matches!(
        container.elements().first(),
        Some(Element::Partial(
            PartialElement::InlineSpanClose(_) | PartialElement::InlineSizeClose(_)
        ))
    );
    let tail_break = matches!(span_tail, Some(SpanListCloseTail::Break))
        && (close_only_paragraph || close_led_paragraph);
    let tail_bare =
        matches!(span_tail, Some(SpanListCloseTail::Bare)) && !close_only_paragraph;
    let tail_lead =
        matches!(span_tail, Some(SpanListCloseTail::Lead)) && !close_only_paragraph;
    let tail_fold =
        matches!(span_tail, Some(SpanListCloseTail::Fold)) && close_only_paragraph;
    let label_tail = state.label_list_close_tail.take();
    let label_break = matches!(label_tail, Some(SpanListCloseTail::Break));
    let label_bare = matches!(label_tail, Some(SpanListCloseTail::Bare));
    let understrike_tail = state.understrike_list_close_tail.take();
    let understrike_break = matches!(understrike_tail, Some(SpanListCloseTail::Break));
    let understrike_bare = matches!(understrike_tail, Some(SpanListCloseTail::Bare));
    let understrike_lead = matches!(understrike_tail, Some(SpanListCloseTail::Lead));
    let understrike_fold = matches!(understrike_tail, Some(SpanListCloseTail::Fold));
    let understrike_fold_bare =
        understrike_fold && (!state.stopped_tail_blank || close_only_paragraph);
    if understrike_break || understrike_bare || understrike_fold || understrike_lead {
        active.retire_span_scopes();
        active.retire_size_scopes();
        active.drop_anchor_scopes();
        if (understrike_break || understrike_lead)
            && !matches!(container.elements().first(), Some(Element::LineBreak))
        {
            container.elements_mut().insert(0, Element::LineBreak);
        }
    }
    let span_blank = mem::replace(&mut state.span_blank_armed, false);
    let blank_tail_split = paragraph_has_scope_close(container)
        && ev.post_list_position
        && ev.tail_scope_open
        && ev.pending_had_content
        && ev.pending_has_no_scope_close
        && (span_blank
            || ev.pending_trailing_blank
                && span_tail.is_none()
                && label_tail.is_none()
                && understrike_tail.is_none());
    if blank_tail_split {
        push_post_list_blank_break(&mut state.output);
    }
    let starts_in_scored_span = active.has_scored_scope();
    let starts_in_inline_scope = active.has_active_scope();
    let previous_is_own_chunk_block = collapsible_heading_body
        || state.previous_heading_collapsible_tail
        || state.previous_was_aligned_image
        || matches!(
            state.output.last(),
            Some(Element::List { .. } | Element::Table(_) | Element::Collapsible { .. })
        )
        || matches!(
            state.output.last(),
            Some(Element::Container(container))
                if matches!(
                    container.ctype(),
                    ContainerType::Header(_)
                        | ContainerType::Blockquote
                        | ContainerType::Align(_)
                        | ContainerType::Div
                        | ContainerType::Note
                )
        );
    let reopens_paragraph_after_separator = starts_in_inline_scope
        && state.output.last().is_some_and(|element| {
            matches!(
                element,
                Element::HorizontalRule
                    | Element::ClearFloat(_)
                    | Element::Module(_)
                    | Element::Style(_)
            ) || is_wikidot_clear_float_div(element)
                || element.is_content_separator()
        });
    let follows_table = matches!(
        state.output.last(),
        Some(
            Element::Table(_) | Element::BibliographyBlock { .. } | Element::List { .. }
        )
    ) || (matches!(
        state.output.last(),
        Some(Element::DefinitionList(_))
    ) && active
        .anchor_position()
        .is_some_and(|position| !active.scope_is_scored(position)));
    if (empty_footnote_tail_bare || label_break || tail_lead)
        && !state.output.is_empty()
        && state.paragraph_group.is_none()
    {
        if !matches!(container.elements().first(), Some(Element::LineBreak)) {
            container.elements_mut().insert(0, Element::LineBreak);
        }
    } else if starts_in_inline_scope
        && !ev.loose_split_paragraph
        && !collapsible_heading_tail
        && !reopens_paragraph_after_separator
        && (!follows_table || tail_break)
        && !tail_bare
        && !tail_fold
        && !blank_tail_split
        && (!previous_is_own_chunk_block || tail_break)
        && !state.output.is_empty()
        && state.paragraph_group.is_none()
        && !(close_only_paragraph
            && (post_span_ends_with_literal_color_close(&state.output)
                || matches!(state.output.last(), Some(Element::FootnoteBlock { .. }))))
        && !(starts_in_scored_span
            && matches!(state.output.last(), Some(Element::FootnoteBlock { .. })))
    {
        container.elements_mut().insert(0, Element::LineBreak);
    }
    let continued_from_paragraph =
        state.paragraph_group.is_some() || previous_is_own_chunk_block;
    let trailing_aligned_image_id_spans =
        if state.previous_was_aligned_image && close_only_paragraph {
            active_id_span_wrappers(active)
        } else {
            None
        };
    let open_only_before_aligned_image = !container.elements().is_empty()
        && container.elements().iter().all(|item| {
            matches!(
                item,
                Element::Partial(
                    PartialElement::InlineSpanOpen(..)
                        | PartialElement::InlineSizeOpen(..)
                )
            )
        })
        && next_element.is_some_and(is_wikidot_aligned_image);
    active.leading_space_moves_out = false;
    let had_elements = !container.elements().is_empty();
    let spanning_anchor = spanning_anchor_for_paragraph(active, container.elements());
    let effects = lower_sequence(
        container.elements_mut(),
        valid,
        ordinal,
        active,
        trim_next_break,
        bib,
        LowerSeqFlags {
            root_structural_boundary: false,
            segment: !open_only_before_aligned_image,
            bare_root: false,
            after_collapsible: matches!(
                state.output.last(),
                Some(Element::Collapsible { .. })
            ),
            after_table: matches!(state.output.last(), Some(Element::Table(_))),
            after_closed_block: state
                .output
                .last()
                .is_some_and(wikidot_scored_anchor_ends_at_block),
        },
    );
    active.pend_all();
    if let Some((_, wrapper)) = spanning_anchor
        && container.elements().is_empty()
    {
        container
            .elements_mut()
            .push(wrapper.wrap(vec![Element::Partial(
                PartialElement::WikidotEmptyInlineOwner,
            )]));
    }
    let is_centered_paragraph = paragraph_attributes.get().contains_key("style");
    let scored_anchor_empty_before_div = !effects.scored_span_closed_anywhere
        && matches!(
            container.elements().last(),
            Some(Element::Anchor { elements, .. })
                if elements.iter().all(|item| {
                    matches!(
                        item,
                        Element::Partial(
                            PartialElement::WikidotEmptyInlineOwner
                                | PartialElement::WikidotEmptyRawSpan
                        )
                    )
                })
        )
        && active
            .anchor_position()
            .is_some_and(|position| active.scope_is_scored(position))
        && next_element.is_some_and(|next| {
            matches!(
                next,
                Element::Code(_) | Element::HorizontalRule | Element::ClearFloat(_)
            ) || matches!(
                next,
                Element::Container(next)
                    if matches!(
                        next.ctype(),
                        ContainerType::Div | ContainerType::Blockquote
                    )
            )
        });
    let scored_anchor_empty_before_non_div = scored_anchor_empty_before_div
        && !matches!(
            next_element,
            Some(Element::Container(next)) if next.ctype() == ContainerType::Div
        );
    let scored_anchor_empty_before_code =
        scored_anchor_empty_before_div && matches!(next_element, Some(Element::Code(_)));
    if scored_anchor_empty_before_div && let Some(position) = active.anchor_position() {
        active.pop_istack_through_anchor();
        active.kill_from(position);
        if scored_anchor_empty_before_non_div {
            active.nested_scored_anchor_closers += 1;
            active.nested_scored_anchor_crossed_block = true;
        }
        if !scored_anchor_empty_before_code {
            state.trim_break_after_scored_anchor_div = true;
        }
    }
    let scored_anchor_before_footnote_block = state.has_footnotes
        && !scored_anchor_empty_before_div
        && matches!(next_element, Some(Element::FootnoteBlock { .. }))
        && matches!(
            container.elements().last(),
            Some(Element::Anchor { elements, .. })
                if elements.iter().all(|item| {
                    matches!(
                        item,
                        Element::Partial(
                            PartialElement::WikidotEmptyInlineOwner
                                | PartialElement::WikidotEmptyRawSpan
                        )
                    )
                })
        )
        && active
            .anchor_position()
            .is_some_and(|position| active.scope_is_scored(position));
    if scored_anchor_before_footnote_block
        && let Some(position) = active.anchor_position()
    {
        active.pop_istack_through_anchor();
        active.kill_from(position);
        active.nested_scored_anchor_closers += 1;
        active.nested_scored_anchor_crossed_block = true;
    }
    let scored_close_anchor_before_bibliography = effects.scored_span_closed_at_start
        && state.paragraph_group.is_none()
        && matches!(state.output.last(), Some(Element::FootnoteBlock { .. }))
        && matches!(next_element, Some(Element::BibliographyBlock { .. }))
        && container.elements().len() == 1
        && matches!(
            container.elements().first(),
            Some(Element::Anchor { elements, .. })
                if elements.iter().all(|item| {
                    matches!(
                        item,
                        Element::Partial(
                            PartialElement::WikidotEmptyInlineOwner
                                | PartialElement::WikidotEmptyRawSpan
                        )
                    )
                })
        );
    if scored_close_anchor_before_bibliography
        && let Some(position) = active.anchor_position()
    {
        active.pop_istack_through_anchor();
        active.kill_from(position);
    }
    let scored_anchor_after_anchor = effects.scored_anchor_opened_at_start
        && !state.previous_scored_close
        && state.paragraph_group.as_ref().is_some_and(|group| {
            matches!(group.elements.last(), Some(Element::Anchor { .. }))
        });
    let scored_span_after_span = effects.scored_span_opened_at_start
        && !effects.scored_anchor_opened_at_start
        && !state.previous_scored_close
        && state
            .paragraph_group
            .as_ref()
            .is_some_and(|group| group.ends_with_plain_span_close);
    let joins_previous = !is_centered_paragraph
        && !scored_anchor_after_anchor
        && !scored_span_after_span
        && (state.previous_scored_close
            || effects.scored_span_opened_at_start
            || effects.scored_span_closed_at_start);

    if !joins_previous {
        flush_paragraph_group(&mut state.output, &mut state.paragraph_group, false);
    }
    let scored_span_follows_horizontal_rule = effects.scored_span_opened_at_start
        && state.paragraph_group.is_none()
        && matches!(state.output.last(), Some(Element::HorizontalRule));
    let scored_span_follows_div = effects.scored_span_opened_at_start
        && state.paragraph_group.is_none()
        && matches!(
            state.output.last(),
            Some(Element::Container(container))
                if container.ctype() == ContainerType::Div
        );
    let scored_anchor_follows_heading = effects.scored_anchor_opened_at_start
        && state.paragraph_group.is_none()
        && matches!(
            state.output.last(),
            Some(Element::Container(container))
                if matches!(container.ctype(), ContainerType::Header(_))
        );
    let scored_anchor_follows_footnote_block_ws_break = effects
        .scored_anchor_opened_at_start
        && state.paragraph_group.is_none()
        && state.has_footnotes
        && matches!(
            state.output.as_slice(),
            [
                ..,
                Element::FootnoteBlock {
                    wikidot_inline_suffix: true,
                    wikidot_tail_attached: false,
                    ..
                },
                Element::LineBreak,
            ]
        );
    if scored_anchor_follows_footnote_block_ws_break {
        state.output.pop();
    }
    let scored_anchor_follows_footnote_block =
        scored_anchor_follows_footnote_block_ws_break
            || (effects.scored_anchor_opened_at_start
                && state.paragraph_group.is_none()
                && state.has_footnotes
                && matches!(
                    state.output.last(),
                    Some(Element::FootnoteBlock {
                        wikidot_inline_suffix: false,
                        ..
                    })
                ));
    let scored_close_at_start_bare = effects.scored_span_closed_at_start
        && state.paragraph_group.is_none()
        && container.elements().is_empty();
    let scored_span_before_note = !starts_in_scored_span
        && active.has_scored_scope()
        && !effects.scored_span_closed_anywhere
        && matches!(
            next_element,
            Some(Element::Container(next)) if next.ctype() == ContainerType::Note
        );
    let group = state.paragraph_group.get_or_insert_with(|| ParagraphGroup {
        wrapped: is_centered_paragraph
            || (!scored_anchor_empty_before_div
                && !state.bare_scored_span_close_after_list
                && !scored_anchor_before_footnote_block
                && !scored_close_anchor_before_bibliography
                && !scored_span_before_note
                && !scored_close_at_start_bare
                && !scored_span_follows_horizontal_rule
                && !scored_span_follows_div
                && !scored_anchor_follows_heading
                && !scored_anchor_follows_footnote_block
                && !empty_footnote_tail_bare
                && !collapsible_heading_tail
                && !tail_break
                && !tail_bare
                && !tail_lead
                && !tail_fold
                && !label_break
                && !label_bare
                && !understrike_break
                && !understrike_bare
                && !understrike_lead
                && !understrike_fold_bare
                && (follows_table
                    || reopens_paragraph_after_separator
                    || blank_tail_split && !close_only_paragraph
                    || ev.loose_split_paragraph
                    || starts_in_scored_span
                    || !starts_in_inline_scope
                    || continued_from_paragraph)),
        attributes: paragraph_attributes,
        elements: Vec::new(),
        ends_with_scored_span: false,
        ends_with_plain_span_close: false,
        ends_at_advanced_table: false,
    });
    let paragraph_has_visible_size_content = container
        .elements()
        .iter()
        .any(element_has_visible_size_content);
    group.elements.append(container.elements_mut());
    if group.elements.is_empty()
        && let Some(id_spans) = trailing_aligned_image_id_spans
    {
        group.elements = wrap_scope_elements(&id_spans, Vec::new());
    }
    if ((effects.saw_empty_inline_owner && !active.drop_empty_inline_owner_paragraph)
        || (is_centered_paragraph && had_elements))
        && group.elements.is_empty()
    {
        group
            .attributes
            .insert(WIKIDOT_CONTROL_ONLY_PARAGRAPH_MARKER, Cow::Borrowed(""));
    }
    group.ends_with_scored_span = effects.scored_span_at_end;
    group.ends_with_plain_span_close = effects.plain_span_closed_at_end;
    state.previous_scored_close =
        effects.scored_span_at_end || effects.scored_inner_anchor_join_at_end;
    state.bare_scored_span_close_after_list = false;
    if paragraph_has_visible_size_content {
        active.advance_size_empty_raw_unit();
    }
    state.previous_heading_collapsible_tail = collapsible_heading_tail
        || collapsible_heading_tail_paragraph
        || heading_line_ended;
    state.previous_was_aligned_image = false;
}

#[allow(clippy::too_many_arguments)]
fn lower_root_block_element<'t>(
    state: &mut RootSequenceState<'t>,
    mut element: Element<'t>,
    next_element: Option<&Element<'t>>,
    valid: &BTreeSet<usize>,
    ordinal: &mut usize,
    active: &mut ActiveScopes<'t>,
    trim_next_break: &mut bool,
    bib: &mut Option<BibliographyLowering<'_, 't>>,
) {
    if matches!(
        &element,
        Element::Table(table) if table.table_type == TableType::Advanced
    ) && let Some(group) = state.paragraph_group.as_mut()
    {
        group.ends_at_advanced_table = true;
    }
    flush_paragraph_group(&mut state.output, &mut state.paragraph_group, false);
    if align_head_joins_previous_chunk(&state.output, &element, active)
        && let Some(position) = active.anchor_position()
    {
        active.kill_from(position);
    }
    strip_redundant_align_head_breaks(&mut element, active);
    if let Element::Container(container) = &mut element
        && matches!(container.ctype(), ContainerType::Align(_))
        && !matches!(
            container.elements().first(),
            Some(Element::LineBreaks(count)) if count.get() == 2
        )
        && active.reopens_span()
        && active.innermost_span_or_size_not_crossed_or_led()
    {
        container.elements_mut().insert(
            0,
            Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap()),
        );
    }
    if let Element::Container(container) = &mut element
        && container.ctype() == ContainerType::Align(Alignment::Center)
        && active.all_span_or_size_crossed_enclosing_block()
        && !active.innermost_span_or_size_post_center_segment()
        && matches!(
            container.elements().first(),
            Some(Element::LineBreaks(count)) if count.get() == 2
        )
        && matches!(
            state.output.last(),
            Some(Element::Container(prev))
                if matches!(prev.ctype(), ContainerType::Span | ContainerType::Size)
                    && !prev.elements().is_empty()
                    && prev
                        .elements()
                        .iter()
                        .all(|el| matches!(el, Element::LineBreak | Element::LineBreaks(_)))
        )
    {
        container.elements_mut().remove(0);
    }
    let current_is_aligned_image = is_wikidot_aligned_image(&element)
        || is_wikidot_reopened_heading_image_div(&element);
    if state.previous_was_aligned_image
        && is_wikidot_heading(&element)
        && let Some(wrapper) = active.heading.wrapper.take()
    {
        active.kill_scope(wrapper);
        active.heading.wrapper_dying = false;
    }
    let scope_before = active.outer_active_position();
    let is_explicit_block_list = matches!(
        &element,
        Element::List {
            wikidot_explicit_block: true,
            ..
        }
    );
    let block_kind = (
        matches!(&element, Element::Container(c) if c.ctype() == ContainerType::Align(Alignment::Center)),
        matches!(&element, Element::HorizontalRule),
    );
    match &mut element {
        Element::List { attributes, .. } => {
            state.list_close_tail = span_list_close_tail_of(attributes);
            state.understrike_list_close_tail =
                understrike_list_close_tail_of(attributes);
            state.label_list_close_tail = format_label_list_close_tail_of(attributes);
            state.stopped_tail_blank = understrike_tail_blank_of(attributes);
            state.span_blank_armed = span_blank_tail_of(attributes);
            state.scope_closed_in_last_list = active.has_span_or_size_scope()
                && list_items_close_inline_scope(&element);
        }
        _ => {
            state.list_close_tail = None;
            state.understrike_list_close_tail = None;
            state.label_list_close_tail = None;
            state.stopped_tail_blank = false;
            state.span_blank_armed = false;
            state.scope_closed_in_last_list = false;
        }
    }
    let previous_next_reopen = active.heading.next_is_reopen_collapsible;
    let previous_next_reopen_image = active.heading.next_is_reopen_heading_image;
    let previous_in_reopen_image = active.heading.in_reopen_heading_image;
    active.heading.next_is_reopen_collapsible = is_wikidot_heading(&element)
        && next_element.is_some_and(is_wikidot_reopen_collapsible_frame);
    active.heading.next_is_reopen_heading_image = is_wikidot_heading(&element)
        && next_element.is_some_and(is_wikidot_reopened_heading_image_div);
    active.heading.in_reopen_heading_image =
        is_wikidot_reopened_heading_image_div(&element);
    if active.has_active_scope()
        && matches!(
            state.output.last(),
            Some(Element::Container(prev))
                if prev.ctype() == ContainerType::Paragraph
                    && prev
                        .attributes()
                        .get()
                        .contains_key(WIKIDOT_CENTERED_RUN_PARAGRAPH_MARKER)
        )
        && let Element::Collapsible(collapsible) = &mut element
        && !matches!(
            collapsible.elements.first(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        )
    {
        collapsible.elements.insert(
            0,
            Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap()),
        );
    }
    let prev_needs_id_span_sep = match state.output.last() {
        Some(Element::DefinitionList(_)) => true,
        Some(Element::Container(prev))
            if matches!(prev.ctype(), ContainerType::Align(_)) =>
        {
            true
        }
        Some(Element::Container(prev))
            if prev.ctype() == ContainerType::Paragraph
                && !prev.elements().is_empty()
                && !prev.elements().iter().all(is_break_only_inline_tree) =>
        {
            true
        }
        _ => false,
    };
    if prev_needs_id_span_sep
        && matches!(
            &element,
            Element::Container(c) if matches!(c.ctype(), ContainerType::Align(_))
        )
        && let Some(id_spans) = active_id_span_wrappers(active)
    {
        state
            .output
            .push(Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                wrap_scope_elements(&id_spans, Vec::new()),
                AttributeMap::new(),
            ))));
    }
    let is_bottom_hide_link = matches!(
        &element,
        Element::WikidotBlockFrame(frame)
            if frame.collapsible_link.is_some()
                && frame
                    .attributes
                    .get()
                    .get("class")
                    .is_some_and(|c| c.as_ref() == "collapsible-block-unfolded-link")
    );
    let is_bare_span_close_after_explicit_list = matches!(
        &element,
        Element::Partial(PartialElement::InlineSpanClose(_))
    ) && matches!(
        state.output.last(),
        Some(Element::List {
            wikidot_explicit_block: true,
            ..
        })
    );
    let mut sequence = vec![element];
    let seq_effects = lower_sequence(
        &mut sequence,
        valid,
        ordinal,
        active,
        trim_next_break,
        bib,
        LowerSeqFlags {
            root_structural_boundary: true,
            segment: true,
            bare_root: true,
            after_collapsible: matches!(
                state.output.last(),
                Some(Element::Collapsible { .. })
            ),
            after_table: matches!(state.output.last(), Some(Element::Table(_))),
            after_closed_block: state
                .output
                .last()
                .is_some_and(wikidot_scored_anchor_ends_at_block),
        },
    );
    active.heading.next_is_reopen_collapsible = previous_next_reopen;
    active.heading.next_is_reopen_heading_image = previous_next_reopen_image;
    active.heading.in_reopen_heading_image = previous_in_reopen_image;
    if is_explicit_block_list {
        fold_scope_break_unit(&mut state.output, &mut sequence);
    }
    if matches!(
        state.output.last(),
        Some(
            Element::DefinitionList(_)
                | Element::List {
                    wikidot_explicit_block: false,
                    ..
                }
        )
    ) && scope_before.is_some_and(|pos| {
        active.scopes[pos].kind == ScopeKind::Anchor && active.scopes[pos].scored
    }) && sequence.len() == 1
        && matches!(
            &sequence[0],
            Element::Container(container)
                if container.ctype() == ContainerType::Blockquote
                    && matches!(
                        container.elements(),
                        [
                            Element::Anchor { elements, .. },
                            Element::Container(paragraph),
                        ] if elements.is_empty()
                            && paragraph.ctype() == ContainerType::Paragraph
                    )
        )
        && let Element::Container(mut container) = sequence.pop().unwrap()
    {
        let paragraph = container.elements_mut().pop().unwrap();
        sequence.push(paragraph);
    }
    record_loose_scope_block(active, block_kind.0, block_kind.1);
    let scope_continues =
        scope_before.is_some() && scope_before == active.outer_active_position();
    append_root_sequence(&mut state.output, &mut sequence, scope_continues);
    if state.previous_heading_collapsible_tail
        && is_bottom_hide_link
        && let Some(wrapper) = active.heading.wrapper.take()
    {
        active.kill_scope(wrapper);
    }
    if state.trim_break_after_scored_anchor_div {
        state.trim_break_after_scored_anchor_div = false;
        *trim_next_break = true;
    }
    if current_is_aligned_image {
        active.advance_size_empty_raw_unit();
    }
    state.previous_scored_close = false;
    state.bare_scored_span_close_after_list =
        is_bare_span_close_after_explicit_list && seq_effects.scored_span_at_end;
    state.previous_heading_collapsible_tail = false;
    state.previous_was_aligned_image = current_is_aligned_image;
}

fn lower_root_sequence<'t>(
    elements: &mut Vec<Element<'t>>,
    valid: &BTreeSet<usize>,
    ordinal: &mut usize,
    active: &mut ActiveScopes<'t>,
    trim_next_break: &mut bool,
    bib: &mut Option<BibliographyLowering<'_, 't>>,
) {
    split_code_children_of_format_containers(elements);
    split_scored_anchor_after_blank_anchor(elements);
    swallow_wikidot_simple_table_multiline_scored_anchor(elements);
    let has_footnotes = elements
        .iter()
        .any(|element| matches!(element, Element::FootnoteBlock { .. }))
        && elements.iter().any(subtree_contains_footnote);
    let mut state = RootSequenceState {
        output: Vec::with_capacity(elements.len()),
        paragraph_group: None,
        previous_scored_close: false,
        bare_scored_span_close_after_list: false,
        trim_break_after_scored_anchor_div: false,
        previous_heading_collapsible_tail: false,
        previous_was_aligned_image: false,
        pending: Vec::new(),
        list_close_tail: None,
        understrike_list_close_tail: None,
        label_list_close_tail: None,
        scope_closed_in_last_list: false,
        stopped_tail_blank: false,
        span_blank_armed: false,
        has_footnotes,
    };

    let mut iter = mem::take(elements).into_iter().peekable();
    while let Some(mut element) = iter.next() {
        let is_paragraph = matches!(
            &element,
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
        );
        let treat_aligned_image_as_block = is_wikidot_aligned_image(&element)
            && (active.has_active_scope()
                || state.paragraph_group.is_some()
                || state.pending.iter().any(contains_inline_scope_control));
        if !is_paragraph && element.paragraph_safe() && !treat_aligned_image_as_block {
            state.pending.push(element);
            continue;
        }
        if is_paragraph
            && let Element::Container(container) = &mut element
            && row_suffix_paragraph_follows_foster(container, &state.output, active)
        {
            state.pending.extend(mem::take(container.elements_mut()));
            continue;
        }
        let post_list_position = output_ends_with_explicit_list(&state.output);
        let scan_content_tail = post_list_position
            || matches!(
                element,
                Element::List {
                    wikidot_explicit_block: true,
                    ..
                }
            );
        let scan_size_tail = active.has_size_scope()
            || state.pending.iter().any(|element| {
                matches!(
                    element,
                    Element::Partial(PartialElement::InlineSizeOpen(..))
                )
            });
        let mut pending_scan = None;
        if !state.pending.is_empty() && (scan_content_tail || scan_size_tail) {
            let mut scan = PendingTailScan::default();
            for element in state.pending.as_slice() {
                match element {
                    Element::LineBreak | Element::LineBreaks(_) => {}
                    Element::Text(text) => {
                        let text = text.trim();
                        if !text.is_empty() {
                            scan.has_content = true;
                            if !matches!(
                                text,
                                "**" | "//"
                                    | "__"
                                    | "^^"
                                    | ",,"
                                    | "--"
                                    | "—"
                                    | "{{"
                                    | "}}"
                            ) {
                                scan.has_tail_prose = true;
                            }
                        }
                    }
                    _ => scan.has_content = true,
                }
                if !scan.has_visible_size_content
                    && element_has_visible_size_content(element)
                {
                    scan.has_visible_size_content = true;
                }
                if !scan.has_scope_close && is_scope_close_partial(element) {
                    scan.has_scope_close = true;
                }
                if scan.has_content
                    && scan.has_tail_prose
                    && scan.has_visible_size_content
                    && scan.has_scope_close
                {
                    break;
                }
            }
            pending_scan = Some(scan);
        }
        let pending_had_content =
            pending_scan.as_ref().is_some_and(|scan| scan.has_content);
        let pending_has_tail_prose = pending_scan
            .as_ref()
            .is_some_and(|scan| scan.has_tail_prose);
        let pending_has_visible_size_content = pending_scan
            .as_ref()
            .is_some_and(|scan| scan.has_visible_size_content);
        let pending_has_no_scope_close = pending_scan
            .as_ref()
            .is_some_and(|scan| !scan.has_scope_close);
        let pending_trailing_blank = state.pending.last().is_some_and(|tail| {
            matches!(tail, Element::Text(text) if text.trim().is_empty() && text.contains('\n'))
        });
        let tail_scope_open = active.has_span_or_size_scope();
        let pending_closes_scored_span_after_list = post_list_position
            && state.pending.iter().all(|el| {
                matches!(
                    el,
                    Element::LineBreak
                        | Element::LineBreaks(_)
                        | Element::Partial(PartialElement::InlineSpanClose(_))
                ) || matches!(el, Element::Text(text) if text.trim().is_empty())
            })
            && state.pending.iter().any(|el| {
                matches!(el, Element::Partial(PartialElement::InlineSpanClose(_)))
            })
            && active
                .iter_active_rev()
                .any(|scope| scope.kind == ScopeKind::Span && scope.scored);
        let pending_closes_scored_anchor_after_blockquote =
            matches!(
                state.output.last(),
                Some(Element::Container(container))
                    if container.ctype() == ContainerType::Blockquote
            ) && state.pending.iter().any(|el| {
                matches!(
                    el,
                    Element::Partial(PartialElement::InlineAnchorOpen(attrs, _))
                        if attrs.get().contains_key("data-ftml-score-anchor")
                )
            }) && state.pending.iter().any(|el| {
                matches!(el, Element::Partial(PartialElement::InlineAnchorClose(_)))
            });
        let pending_closes_scored_anchor_after_footnote =
            matches!(
                state.output.as_slice(),
                [.., Element::Anchor { .. }, Element::FootnoteBlock { .. }]
            ) && state.pending.iter().all(|el| {
                matches!(
                    el,
                    Element::LineBreak
                        | Element::LineBreaks(_)
                        | Element::Partial(PartialElement::InlineAnchorClose(_))
                ) || matches!(el, Element::Text(text) if text.trim().is_empty())
            }) && state.pending.iter().any(|el| {
                matches!(el, Element::Partial(PartialElement::InlineAnchorClose(_)))
            });
        active.bare_lead_into_final_list =
            active.breaks_after_bare_lead_list == Some(iter.len());
        let pending_flush = flush_root_pending(
            &mut state.output,
            &mut state.paragraph_group,
            &mut state.pending,
            RootFlushState {
                valid,
                ordinal,
                active,
                trim_next_break,
                bib,
            },
            Some(&element),
            state.scope_closed_in_last_list,
        );
        if pending_flush.flushed {
            state.previous_scored_close = false;
            state.bare_scored_span_close_after_list =
                (pending_closes_scored_span_after_list
                    && !active.has_scored_span_scope())
                    || ((pending_closes_scored_anchor_after_blockquote
                        || pending_closes_scored_anchor_after_footnote)
                        && !active.has_anchor_scope());
            if pending_has_visible_size_content {
                active.advance_size_empty_raw_unit();
            }
        }
        let ev = PendingFlushEvidence {
            pending_had_content,
            pending_has_no_scope_close,
            pending_trailing_blank,
            post_list_position,
            tail_scope_open,
            loose_split_paragraph: pending_flush.loose_split_paragraph,
            flushed: pending_flush.flushed,
        };
        apply_second_list_sptail_gates(&mut state, active, &element, &ev);
        if post_list_position
            && pending_has_tail_prose
            && matches!(state.list_close_tail, Some(SpanListCloseTail::Lead))
            && !active.has_span_or_size_scope()
        {
            state.list_close_tail = None;
            state.span_blank_armed = false;
        }
        if let Element::Container(container) = &mut element
            && container.ctype() == ContainerType::Paragraph
        {
            lower_root_paragraph_element(
                &mut state,
                container,
                iter.peek(),
                &ev,
                valid,
                ordinal,
                active,
                trim_next_break,
                bib,
            );
            continue;
        }
        lower_root_block_element(
            &mut state,
            element,
            iter.peek(),
            valid,
            ordinal,
            active,
            trim_next_break,
            bib,
        );
    }

    flush_root_pending(
        &mut state.output,
        &mut state.paragraph_group,
        &mut state.pending,
        RootFlushState {
            valid,
            ordinal,
            active,
            trim_next_break,
            bib,
        },
        None,
        state.scope_closed_in_last_list,
    );
    flush_paragraph_group(&mut state.output, &mut state.paragraph_group, false);
    top_up_crossing_anchor_color_breaks(&mut state.output);
    *elements = state.output;
}

fn count_trailing_breaks(elements: &[Element<'_>]) -> usize {
    let mut breaks = 0usize;
    for element in elements.iter().rev() {
        match element {
            Element::LineBreak => breaks += 1,
            Element::LineBreaks(count) => breaks += count.get() as usize,
            Element::Text(text) if text.trim().is_empty() => {}
            _ => break,
        }
    }
    breaks
}

fn scope_tail_ends_with_break(elements: &[Element<'_>]) -> bool {
    let mut current = elements.last();
    loop {
        match current {
            Some(Element::LineBreak) => return true,
            Some(Element::Container(container))
                if is_inline_scope_ctype(container.ctype()) =>
            {
                current = container.elements().last();
            }
            Some(Element::Anchor { elements, .. }) => {
                current = elements.last();
            }
            Some(Element::Color(color)) => {
                let ColorElement { elements, .. } = color.as_ref();
                current = elements.last();
            }
            _ => return false,
        }
    }
}

/// Whether `element`'s deep tail is exactly the scope break unit `chain`:
/// the chain's wrappers wrap a trailing break, possibly nested inside
/// other inline-scope wrappers (e.g. the head segment `Bold[Span[br]]`
/// of a strong that opened its span before an explicit list carries the
/// span break unit at its tail; the strong-x family).
fn deep_tail_is_break_unit(
    element: &Element<'_>,
    chain: &[(ContainerType, AttributeMap<'_>)],
) -> bool {
    match element {
        Element::LineBreak => chain.is_empty(),
        Element::Container(container) if is_inline_scope_ctype(container.ctype()) => {
            let nested = chain.first().is_some_and(|(ctype, attributes)| {
                container.ctype() == *ctype && container.attributes() == attributes
            });
            if nested {
                container
                    .elements()
                    .last()
                    .is_some_and(|last| deep_tail_is_break_unit(last, &chain[1..]))
            } else {
                container
                    .elements()
                    .last()
                    .is_some_and(|last| deep_tail_is_break_unit(last, chain))
            }
        }
        Element::Anchor { elements, .. } => elements
            .last()
            .is_some_and(|last| deep_tail_is_break_unit(last, chain)),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            elements
                .last()
                .is_some_and(|last| deep_tail_is_break_unit(last, chain))
        }
        _ => false,
    }
}

fn paragraph_group_has_content(elements: &[Element<'_>]) -> bool {
    elements.iter().any(|element| {
        !matches!(element, Element::Partial(_))
            && !matches!(element, Element::Text(text) if text.is_empty())
    })
}

fn scope_break_unit_chain<'t>(
    element: &Element<'t>,
) -> Option<Vec<(ContainerType, AttributeMap<'t>)>> {
    let mut current = element;
    if let Element::Container(container) = current
        && container.ctype() == ContainerType::Paragraph
    {
        if container.elements().len() != 1 {
            return None;
        }
        current = &container.elements()[0];
    }
    let mut chain = Vec::new();
    loop {
        match current {
            Element::Container(container)
                if matches!(
                    container.ctype(),
                    ContainerType::Span | ContainerType::Size
                ) =>
            {
                chain.push((container.ctype(), container.attributes().clone()));
                if container.elements().len() != 1 {
                    return None;
                }
                current = &container.elements()[0];
            }
            Element::LineBreak => break,
            _ => return None,
        }
    }
    if chain.is_empty() { None } else { Some(chain) }
}

fn amend_scope_tail<'t>(
    elements: &mut Vec<Element<'t>>,
    chain: &[(ContainerType, AttributeMap<'t>)],
) -> bool {
    if chain.is_empty() {
        if elements.iter().all(|element| {
            matches!(
                element,
                Element::Partial(
                    PartialElement::WikidotEmptyInlineOwner
                        | PartialElement::WikidotEmptyRawSpan
                )
            )
        }) {
            return false;
        }
        if !scope_tail_ends_with_break(elements) {
            elements.push(Element::LineBreak);
        }
        return true;
    }
    match elements.last_mut() {
        Some(Element::Container(container))
            if container.ctype() == chain[0].0
                && container.attributes() == &chain[0].1 =>
        {
            amend_scope_tail(container.elements_mut(), &chain[1..])
        }
        Some(Element::Anchor { elements, .. }) => amend_scope_tail(elements, chain),
        Some(Element::Color(color)) => {
            let ColorElement { elements, .. } = color.as_mut();
            amend_scope_tail(elements, chain)
        }
        _ => false,
    }
}

fn fold_scope_break_unit<'t>(
    output: &mut Vec<Element<'t>>,
    sequence: &mut Vec<Element<'t>>,
) {
    let Some(first) = sequence.first() else {
        return;
    };
    let Some(chain) = scope_break_unit_chain(first) else {
        return;
    };
    if let Some(Element::Container(container)) = output.last()
        && container.ctype() == ContainerType::Paragraph
        && !scope_tail_ends_with_break(container.elements())
        && paragraph_group_has_content(container.elements())
    {
        sequence.remove(0);
        return;
    }
    // Formed-format head segment (strong-x family): the bare format
    // container that carries the continuing span already ends with this
    // break unit at its deep tail. On live that pre-list chunk is a
    // paragraph (joining a preceding paragraph when there is one), so
    // fold the unit away and place the chunk accordingly.
    if !output.is_empty()
        && output.last().is_some_and(|element| {
            matches!(
                element,
                Element::Container(container)
                    if format_kind_of(container.ctype()).is_some()
            ) && deep_tail_is_break_unit(element, &chain)
        })
    {
        let chunk = output.pop().expect("last element checked above");
        if !output.is_empty()
            && let Some(Element::Container(paragraph)) = output.last_mut()
            && paragraph.ctype() == ContainerType::Paragraph
        {
            paragraph.elements_mut().push(chunk);
        } else {
            output.push(Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                vec![chunk],
                AttributeMap::new(),
            ))));
        }
        sequence.remove(0);
        return;
    }
    let amended = match output.last_mut() {
        Some(Element::Container(container))
            if container.ctype() == ContainerType::Paragraph =>
        {
            amend_scope_tail(container.elements_mut(), &chain)
        }
        _ => amend_scope_tail(output, &chain),
    };
    if amended {
        sequence.remove(0);
    }
}

struct RootFlushState<'a, 'b, 't> {
    valid: &'a BTreeSet<usize>,
    ordinal: &'a mut usize,
    active: &'a mut ActiveScopes<'t>,
    trim_next_break: &'a mut bool,
    bib: &'a mut Option<BibliographyLowering<'b, 't>>,
}

struct PendingFlushOutcome {
    flushed: bool,
    loose_split_paragraph: bool,
}

fn loose_lead_from_output(
    output: &[Element<'_>],
    sequence: &[Element<'_>],
) -> Option<LooseLeadKind> {
    if !matches!(sequence.first(), Some(Element::LineBreak)) {
        return None;
    }
    match output.last() {
        Some(Element::Container(container))
            if matches!(container.ctype(), ContainerType::Align(_)) =>
        {
            Some(LooseLeadKind::Align)
        }
        Some(Element::Container(container))
            if matches!(container.ctype(), ContainerType::Div | ContainerType::Note) =>
        {
            Some(LooseLeadKind::OtherBlock)
        }
        Some(
            Element::HorizontalRule | Element::Table(_) | Element::Collapsible { .. },
        ) => Some(LooseLeadKind::OtherBlock),
        _ => None,
    }
}

fn raw_pending_ends_with_newline(sequence: &[Element<'_>]) -> bool {
    matches!(sequence.last(), Some(Element::LineBreak))
}

fn append_breaks_to_loose_tail<'t>(elements: &mut [Element<'t>], count: usize) -> bool {
    let Some(last) = elements.last_mut() else {
        return false;
    };
    match last {
        Element::Container(container)
            if matches!(container.ctype(), ContainerType::Span | ContainerType::Size) =>
        {
            if !append_breaks_to_loose_tail(container.elements_mut(), count) {
                for _ in 0..count {
                    container.elements_mut().push(Element::LineBreak);
                }
            }
            true
        }
        Element::Anchor { elements, .. } => {
            if !append_breaks_to_loose_tail(elements, count) {
                for _ in 0..count {
                    elements.push(Element::LineBreak);
                }
            }
            true
        }
        _ => false,
    }
}

fn loose_tail_ends_with_whitespace_or_break(elements: &[Element<'_>]) -> bool {
    match elements.last() {
        Some(Element::LineBreak | Element::LineBreaks(_)) => true,
        Some(Element::Text(text)) => text.ends_with([' ', '\t', '\r', '\n', '\u{3000}']),
        Some(Element::Container(container)) => {
            loose_tail_ends_with_whitespace_or_break(container.elements())
        }
        Some(Element::Anchor { elements, .. }) => {
            loose_tail_ends_with_whitespace_or_break(elements)
        }
        _ => false,
    }
}

fn append_loose_breaks_or_wrap<'t>(
    active: &ActiveScopes<'t>,
    sequence: &mut Vec<Element<'t>>,
    append_count: usize,
) {
    if !append_breaks_to_loose_tail(sequence, append_count) {
        let mut elements = vec![Element::LineBreak, Element::LineBreak];
        let mut pos = active.active_tail;
        while let Some(current) = pos {
            let scope = &active.scopes[current];
            elements = vec![scope.wrapper.wrap(elements)];
            pos = scope.previous_active;
        }
        sequence.extend(elements);
    }
}

fn record_loose_scope_block(active: &mut ActiveScopes<'_>, centered: bool, horiz: bool) {
    let mut pos = active.active_tail;
    while let Some(cur) = pos {
        let s = &mut active.scopes[cur];
        if !s.scored
            && matches!(
                s.kind,
                ScopeKind::Span | ScopeKind::Size | ScopeKind::Anchor
            )
        {
            if centered && s.kind != ScopeKind::Anchor {
                s.loose.post_center_segment = true;
                s.loose.post_center_has_inline_content = false;
            } else if horiz {
                s.loose.had_horiz = true;
            } else {
                s.loose.had_nested_block = true;
            }
        }
        pos = s.previous_active;
    }
}

fn strip_redundant_align_head_breaks(
    element: &mut Element<'_>,
    active: &ActiveScopes<'_>,
) {
    let Element::Container(container) = element else {
        return;
    };
    if !matches!(container.ctype(), ContainerType::Align(_)) {
        return;
    }
    if !matches!(
        container.elements().first(),
        Some(Element::LineBreaks(count)) if count.get() == 2
    ) {
        return;
    }
    let surviving_span_or_size = match active.anchor_position() {
        Some(anchor_pos) => active.active_positions().into_iter().any(|pos| {
            pos < anchor_pos
                && matches!(active.scopes[pos].kind, ScopeKind::Span | ScopeKind::Size)
        }),
        None => active.has_span_or_size_scope() && active.reopens_span(),
    };
    let drop_breaks = if !surviving_span_or_size {
        true
    } else {
        let Some(top_pos) = active.active_tail else {
            unreachable!("surviving span or size implies active_tail is Some");
        };
        let top = &active.scopes[top_pos];
        !top.scored
            && matches!(top.kind, ScopeKind::Span | ScopeKind::Size)
            && top.loose.lead == Some(LooseLeadKind::OtherBlock)
            && !top.loose.had_inline_content
            && !top.loose.had_horiz
            && !top.loose.had_nested_block
            && !top.loose.post_center_segment
    };
    if drop_breaks {
        container.elements_mut().remove(0);
    }
}

fn element_matches_scope_wrapper(
    element: &Element<'_>,
    wrapper: &ScopeWrapper<'_>,
) -> bool {
    match (element, wrapper) {
        (
            Element::Container(container),
            ScopeWrapper::Container { ctype, attributes },
        ) => container.ctype() == *ctype && container.attributes() == attributes,
        (
            Element::Anchor {
                attributes: elem_attrs,
                target: elem_target,
                ..
            },
            ScopeWrapper::Anchor { attributes, target },
        ) => elem_attrs == attributes && elem_target == target,
        _ => false,
    }
}

fn append_loose_breaks_for_active_scopes<'t>(
    active: &ActiveScopes<'t>,
    sequence: &mut Vec<Element<'t>>,
) {
    let mut chain: Vec<usize> = Vec::new();
    let mut pos = active.active_tail;
    while let Some(current) = pos {
        chain.push(current);
        pos = active.scopes[current].previous_active;
    }
    chain.reverse();
    let mut current_vec = sequence;
    let mut idx = 0;
    while idx < chain.len() {
        let scope = &active.scopes[chain[idx]];
        let matches_last = current_vec
            .last()
            .is_some_and(|el| element_matches_scope_wrapper(el, &scope.wrapper));
        if !matches_last {
            break;
        }
        idx += 1;
        match current_vec.last_mut().expect("checked last above") {
            Element::Container(container) => current_vec = container.elements_mut(),
            Element::Anchor { elements, .. } => current_vec = elements,
            _ => unreachable!(),
        }
    }
    if idx < chain.len() {
        let mut wrapped = vec![Element::LineBreak, Element::LineBreak];
        for &scope_pos in chain[idx..].iter().rev() {
            wrapped = vec![active.scopes[scope_pos].wrapper.wrap(wrapped)];
        }
        current_vec.extend(wrapped);
    } else {
        let needed = if matches!(current_vec.as_slice(), [Element::LineBreak]) {
            1
        } else {
            2
        };
        for _ in 0..needed {
            current_vec.push(Element::LineBreak);
        }
    }
}

fn apply_loose_scope_pending_rules<'t>(
    active: &mut ActiveScopes<'t>,
    sequence: &mut Vec<Element<'t>>,
    next: Option<&Element<'t>>,
    loose_lead_for_pending: Option<LooseLeadKind>,
    raw_pending_newline_tail: bool,
) -> bool {
    let Some(top_pos) = active.active_tail else {
        return false;
    };
    let top_kind = active.scopes[top_pos].kind;
    if active.scopes[top_pos].scored
        || !matches!(
            top_kind,
            ScopeKind::Span | ScopeKind::Size | ScopeKind::Anchor
        )
    {
        return false;
    }
    let seq_has_content = match sequence.last() {
        Some(Element::Container(c))
            if matches!(c.ctype(), ContainerType::Span | ContainerType::Size) =>
        {
            sequence_has_inline_content(c.elements())
        }
        Some(Element::Anchor { elements, .. }) => sequence_has_inline_content(elements),
        _ => false,
    };
    if seq_has_content {
        active.scopes[top_pos].loose.had_inline_content = true;
        if active.scopes[top_pos].loose.post_center_segment {
            active.scopes[top_pos].loose.post_center_has_inline_content = true;
        }
    }
    let l = active.scopes[top_pos].loose;
    let next_para = matches!(next, Some(Element::Container(c)) if c.ctype() == ContainerType::Paragraph);
    let next_coll = matches!(next, Some(Element::Collapsible { .. }));
    let next_div =
        matches!(next, Some(Element::Container(c)) if c.ctype() == ContainerType::Div);
    let next_bq = matches!(next, Some(Element::Container(c)) if c.ctype() == ContainerType::Blockquote);
    let next_adv_table = matches!(
        next,
        Some(Element::Table(table)) if table.table_type == TableType::Advanced
    );
    let next_code = matches!(next, Some(Element::Code(_)));
    let next_foot_or_bib = matches!(
        next,
        Some(Element::FootnoteBlock { .. } | Element::BibliographyBlock { .. })
    );
    let next_hr = matches!(next, Some(Element::HorizontalRule));
    let next_center = matches!(next, Some(Element::Container(c)) if c.ctype() == ContainerType::Align(Alignment::Center));

    let next_align_led_block = next_div
        || next_coll
        || next_adv_table
        || (top_kind != ScopeKind::Anchor && (next_bq || next_code || next_hr));
    let same_line_empty_size_before_coll = next_coll
        && top_kind == ScopeKind::Size
        && !l.had_inline_content
        && !raw_pending_newline_tail;
    if next_align_led_block
        && !same_line_empty_size_before_coll
        && l.lead == Some(LooseLeadKind::Align)
        && !l.content_breaks_used
        && !l.had_nested_block
        && !l.had_horiz
    {
        append_loose_breaks_for_active_scopes(active, sequence);
        active.scopes[top_pos].loose.content_breaks_used = true;
        if next_hr {
            active.scopes[top_pos].loose.had_horiz = true;
        }
        return false;
    }
    if next_foot_or_bib
        && top_kind != ScopeKind::Anchor
        && l.lead == Some(LooseLeadKind::Align)
        && !l.content_breaks_used
        && !l.had_inline_content
        && !l.had_nested_block
    {
        append_loose_breaks_or_wrap(active, sequence, 2);
        active.scopes[top_pos].loose.content_breaks_used = true;
        return false;
    }
    if next_para
        && top_kind != ScopeKind::Anchor
        && l.lead.is_some()
        && !l.content_breaks_used
        && !l.had_inline_content
        && !l.had_nested_block
    {
        append_loose_breaks_or_wrap(active, sequence, 2);
        active.scopes[top_pos].loose.content_breaks_used = true;
        return true;
    }
    if next_para
        && ((l.lead == Some(LooseLeadKind::Align)
            && !l.content_breaks_used
            && l.had_inline_content
            && !l.had_horiz
            && !l.had_nested_block)
            || (l.post_center_segment && l.post_center_has_inline_content))
    {
        append_breaks_to_loose_tail(sequence, 2);
        active.scopes[top_pos].loose.content_breaks_used = true;
        active.scopes[top_pos].loose.post_center_segment = false;
        return true;
    }
    if next_para
        && ((l.lead == Some(LooseLeadKind::OtherBlock)
            && l.had_inline_content
            && !l.had_nested_block)
            || (loose_lead_for_pending.is_some()
                && seq_has_content
                && !l.post_center_segment))
    {
        return true;
    }
    if next_center
        && top_kind != ScopeKind::Anchor
        && l.post_center_segment
        && l.post_center_has_inline_content
        && !loose_tail_ends_with_whitespace_or_break(sequence)
    {
        append_breaks_to_loose_tail(sequence, 2);
        active.scopes[top_pos].loose.post_center_segment = false;
    } else if next_hr
        && top_kind != ScopeKind::Anchor
        && l.lead == Some(LooseLeadKind::Align)
        && !l.content_breaks_used
        && !l.had_horiz
        && l.had_inline_content
        && !loose_tail_ends_with_whitespace_or_break(sequence)
    {
        append_breaks_to_loose_tail(sequence, 2);
        active.scopes[top_pos].loose.had_horiz = true;
    }
    false
}

fn emit_align_led_loose_opener_breaks<'t>(
    output: &[Element<'t>],
    source: &mut std::iter::Peekable<std::vec::IntoIter<Element<'t>>>,
    run: &mut Vec<Element<'t>>,
    active: &mut ActiveScopes<'t>,
) {
    if !matches!(
        output,
        [.., Element::Container(prev), Element::LineBreak]
            if matches!(prev.ctype(), ContainerType::Align(_))
    ) {
        return;
    }
    let has_blank = matches!(source.peek(), Some(Element::Text(t)) if t.as_ref() == "
");
    let next_para = matches!(
        source.peek(),
        Some(Element::Container(c)) if c.ctype() == ContainerType::Paragraph
    );
    if has_blank {
        source.next();
    }
    if has_blank || next_para {
        run.push(Element::LineBreak);
        run.push(Element::LineBreak);
        if let Some(pos) = active.active_tail {
            active.scopes[pos].loose.content_breaks_used = true;
        }
    }
}

fn fostered_note_segment_before_div<'t>(
    output: &[Element<'t>],
    next: Option<&Element<'t>>,
    sequence: &[Element<'t>],
) -> bool {
    if !matches!(
        next,
        Some(Element::Container(container)) if container.ctype() == ContainerType::Div
    ) {
        return false;
    }
    let Some(Element::Table(table)) = output.last() else {
        return false;
    };
    let table_cells_empty = table.rows.iter().all(|row| {
        row.cells.iter().all(|cell| {
            cell.elements.iter().all(|element| {
                matches!(element, Element::LineBreak | Element::LineBreaks(_))
                    || matches!(element, Element::Text(text) if text.trim().is_empty())
            })
        })
    });
    if !table_cells_empty {
        return false;
    }
    let is_scope_run_element = |element: &Element<'t>| {
        matches!(
            element,
            Element::Container(container)
                if matches!(container.ctype(), ContainerType::Span | ContainerType::Size)
        )
    };
    let is_break = |element: &Element<'t>| {
        matches!(element, Element::LineBreak | Element::LineBreaks(_))
    };
    sequence.iter().any(is_scope_run_element)
        && sequence.iter().all(|element| {
            let scope_run = is_scope_run_element(element);
            let line_break = is_break(element);
            scope_run || line_break
        })
}

fn row_suffix_paragraph_follows_foster<'t>(
    container: &Container<'t>,
    output: &[Element<'t>],
    active: &ActiveScopes<'t>,
) -> bool {
    if container.ctype() != ContainerType::Paragraph
        || !container.attributes().get().is_empty()
    {
        return false;
    }
    let children = container.elements();
    let Some(Element::Text(first)) = children.first() else {
        return false;
    };
    if first.as_ref() != "||"
        || !children[1..].iter().all(|element| {
            matches!(
                element,
                Element::Text(_)
                    | Element::LineBreak
                    | Element::LineBreaks(_)
                    | Element::Partial(_)
            )
        })
    {
        return false;
    }
    if !active.has_span_or_size_scope() {
        return false;
    }
    output
        .iter()
        .rev()
        .find(|element| {
            !matches!(
                element,
                Element::Container(container)
                    if matches!(
                        container.ctype(),
                        ContainerType::Paragraph
                            | ContainerType::Div
                            | ContainerType::Span
                            | ContainerType::Size
                    )
            )
        })
        .is_some_and(|element| matches!(element, Element::Table(_)))
}

fn flush_root_pending<'t>(
    output: &mut Vec<Element<'t>>,
    paragraph_group: &mut Option<ParagraphGroup<'t>>,
    pending: &mut Vec<Element<'t>>,
    state: RootFlushState<'_, '_, 't>,
    next: Option<&Element<'t>>,
    // The block just appended to `output` closed an inline span/size scope
    // inside an explicit list's items (item 84(e)).
    scope_closed_in_last_list: bool,
) -> PendingFlushOutcome {
    let RootFlushState {
        valid,
        ordinal,
        active,
        trim_next_break,
        bib,
    } = state;
    if pending.is_empty() {
        return PendingFlushOutcome {
            flushed: false,
            loose_split_paragraph: false,
        };
    }
    let group_flushed = paragraph_group.is_some();
    fn pending_visible_content(element: &Element<'_>) -> bool {
        match element {
            Element::LineBreak | Element::LineBreaks(_) => false,
            Element::Partial(
                PartialElement::InlineSpanOpen(..)
                | PartialElement::InlineSpanClose(_)
                | PartialElement::InlineSizeOpen(..)
                | PartialElement::InlineSizeClose(_),
            ) => false,
            Element::Text(text) => !text.trim().is_empty(),
            Element::Container(container) => {
                container.elements().iter().any(pending_visible_content)
            }
            _ => true,
        }
    }
    let mut open_unscored_spans: Vec<usize> = Vec::new();
    let mut open_span_indices: Vec<usize> = Vec::new();
    for (index, element) in pending.iter().enumerate() {
        match element {
            Element::Partial(PartialElement::InlineSpanOpen(attributes, ..)) => {
                open_span_indices.push(index);
                if !attributes.get().contains_key("data-ftml-score-span") {
                    open_unscored_spans.push(index);
                }
            }
            Element::Partial(PartialElement::InlineSpanClose(_)) => {
                open_span_indices.pop();
                if let Some(&start) = open_unscored_spans.last() {
                    let depth_from = open_span_indices.len();
                    if depth_from < open_unscored_spans.len() {
                        open_unscored_spans.pop();
                    } else {
                        let _ = start;
                    }
                }
            }
            _ => {}
        }
    }
    let pending_has_span_content = !open_unscored_spans.is_empty()
        && open_unscored_spans.last().is_some_and(|&start| {
            pending[start + 1..].iter().any(pending_visible_content)
        })
        || pending.iter().any(|element| {
            matches!(
                element,
                Element::Container(container)
                    if container.ctype() == ContainerType::Span
                        && !container
                            .attributes()
                            .get()
                            .contains_key("data-ftml-score-span")
                        && element_has_visible_content(element)
            )
        });
    let pending_has_format = sequence_contains_format_container(pending)
        || pending.iter().any(|element| {
            matches!(
                element,
                Element::Partial(PartialElement::InlineColorOpen(..))
            )
        });
    let at_explicit_list = next.is_some_and(|next| {
        matches!(
            next,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        )
    });
    let keep_trailing_space = group_flushed
        && at_explicit_list
        && pending_has_format
        && sequence_has_inline_content(pending)
        && pending.iter().all(Element::paragraph_safe)
        && next.is_some_and(formed_chunk_wraps);
    let keep_dying_heading_wrapper = !at_explicit_list
        && paragraph_group
            .as_ref()
            .is_some_and(|group| group.ends_with_scored_span)
        && active.heading.wrapper_dying;
    flush_paragraph_group(output, paragraph_group, keep_trailing_space);
    if !(at_explicit_list && pending_has_format) && !keep_dying_heading_wrapper {
        active.sync_chain_to_istack();
    }
    let scope_before = active.outer_active_position();
    let scope_open_at_start = active.has_active_scope();
    let _scope_is_span_size_only = active.active_scopes_all_span_size();
    // The generic explicit-list predicate for the stopped-segment family;
    // the crossed rejected pair family decides on item shapes instead
    // (62(b)). Both gates apply only at explicit-list boundaries and are
    // mutually exclusive by construction: 62(b) requires the pending run
    // to start with a bare format-open marker and hold no format container;
    // AP60 (B) requires the pending run to contain one.
    // A crossed rejected format pair leaves its pre-list run as bare
    // marker text and scope segments (the markers were lifted out of the
    // format container at flatten time). Live wraps that run in a paragraph
    // exactly when the crossed list's items warrant it (the align/
    // text-before-block/blockquote shapes; see `crossed_pre_list_head_should_wrap`).
    // Quoted-native poisons keep the bare head (d832-full).
    // fw92 head-shape gates: whether the pending run is a bare-marker run
    // (a rejected crossed pair's head) and whether the crossed list warrants
    // a head wrap, independent of each other.
    let pending_is_marker_run = pending_starts_with_format_marker(pending);
    let has_inline_scope =
        active.has_active_scope() || pending.iter().any(contains_inline_scope_control);
    let crossed_head_warrants = next.is_some_and(|next| {
        crossed_pre_list_head_should_wrap(next, has_inline_scope)
            && !subtree_contains_quoted_native_list(next)
    });
    let wrap_crossed_head = crossed_head_warrants && pending_is_marker_run;
    let content_led_marker_head = crossed_head_warrants
        && !pending_is_marker_run
        && pending_ends_with_bare_marker(pending);
    let post_list_anchor_close = matches!(
        output.last(),
        Some(Element::List {
            wikidot_explicit_block: true,
            ..
        })
    ) && matches!(
        pending.first(),
        Some(Element::Partial(PartialElement::InlineAnchorClose(_)))
    );
    if post_list_anchor_close {
        active.retire_innermost_color_scope();
    }
    let mut sequence = mem::take(pending);
    let raw_pending_newline_tail = raw_pending_ends_with_newline(&sequence);
    let crossed_close_abuts_list = output_ends_with_explicit_list(output)
        && active.has_span_or_size_scope()
        && matches!(
            sequence.first(),
            Some(Element::Partial(PartialElement::InlineFormatClose(kind)))
            if matches!(kind, InlineFormatKind::Bold | InlineFormatKind::Italics)
        );
    // Rejected-bold closer attach (item 92): after an align/div-item list,
    // live drops the closer chunk's separator break (`</ul>**`, never
    // `</ul><br>**`). Decided pre-lowering: lowering stamps the chunk into
    // the open scope, hiding the bare break. The 84(e) gate below covers the
    // scope-close-inside variant; this arm covers the open-scope and
    // scopeless variants. Plain-item lists keep the break.
    if matches!(sequence.first(), Some(Element::LineBreak))
        && sequence_has_content(&sequence[1..])
        && pending_is_attached_bold_tail(&sequence)
        && output.last().is_some_and(list_tail_attaches)
    {
        sequence.remove(0);
        // fw92 anchor tail: live keeps the trailing break (`**<br>`). The
        // bare closer's newline glue would otherwise render empty while the
        // orphaned `[[/a]]` close paragraph emits nothing (span/size closes
        // re-add their break in the paragraph arm because those scopes are
        // still alive; the anchor died at the list). Gated to the exact
        // probed shape: attach-drop fired, a close-only anchor-close
        // paragraph follows, and the chunk ends in the space glue.
        if next.is_some_and(is_close_only_anchor_close_paragraph)
            && let Some(Element::Text(space)) = sequence.last()
            && space.as_ref() == " "
        {
            *sequence.last_mut().expect("checked last above") = Element::LineBreak;
        }
    }
    // Table-fostered span tail at root (item 84(b)) and the note-nested
    // companion (84(c), note/collapsible/tab nestings probed at page root):
    // a pending run right after a block whose subtree contains a Table
    // stays in live's inline flow (the seam space survives), because an
    // unclosed table's fostered cell content keeps the flow alive. The
    // fostered paragraph(s) following the table element are transparent to
    // this check. Div/note/collapsible fosters without a table suppress
    // the space, as before.
    let table_foster_precedes = output
        .iter()
        .rev()
        .find(|element| {
            !matches!(
                element,
                Element::Container(container)
                    if container.ctype() == ContainerType::Paragraph
            )
        })
        .is_some_and(subtree_contains_table);
    let loose_lead_for_pending = if !group_flushed {
        loose_lead_from_output(output, &sequence)
    } else {
        None
    };
    let previous_pending_loose_lead = active.pending_loose_lead;
    active.pending_loose_lead = loose_lead_for_pending;
    lower_sequence(
        &mut sequence,
        valid,
        ordinal,
        active,
        trim_next_break,
        bib,
        LowerSeqFlags {
            root_structural_boundary: false,
            segment: true,
            bare_root: !table_foster_precedes,
            after_collapsible: matches!(output.last(), Some(Element::Collapsible { .. })),
            after_table: matches!(output.last(), Some(Element::Table(_))),
            after_closed_block: output
                .last()
                .is_some_and(wikidot_scored_anchor_ends_at_block),
        },
    );
    active.pending_loose_lead = previous_pending_loose_lead;
    let keep_space_before_collapsible = matches!(next, Some(Element::Collapsible { .. }))
        && sequence.iter().any(element_has_real_content);
    if !keep_space_before_collapsible {
        drop_segment_trailing_space(&mut sequence);
    }
    if crossed_close_abuts_list
        && let Some(Element::Container(tail)) = sequence.first_mut()
        && matches!(tail.ctype(), ContainerType::Span | ContainerType::Size)
    {
        strip_crossed_close_tail_leading_space(tail);
    }
    let loose_split_paragraph = apply_loose_scope_pending_rules(
        active,
        &mut sequence,
        next,
        loose_lead_for_pending,
        raw_pending_newline_tail,
    );
    // Post-list inverse-tail break (item 84(e)): the rejected crossing
    // pair's closer chunk follows an explicit list with a bare leading
    // break (the inter-block newline materialised as an element); live
    // renders no break before it. Spread live across all probed variants
    // (span/size scopes, div/note vehicles, text and marker tails).
    if scope_closed_in_last_list
        && matches!(sequence.first(), Some(Element::LineBreak))
        && sequence_has_content(&sequence[1..])
    {
        sequence.remove(0);
    }
    if wrap_crossed_head && !sequence.is_empty() {
        // Live: the pre-list run closes into a fresh paragraph before the
        // explicit list (`<p>**<span><br></span></p><ul>…`). The run can
        // never have been wrapped at gather time (it contains the list), so
        // the wrapper is materialised here, after lowering drained the
        // scope segments it encloses.
        sequence = vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            sequence,
            AttributeMap::new(),
        )))];
        // fw92: live never styles a bare-marker head with the anchor scope
        // (`a-table-cross-align` is `<p>**<br></p>`); span/size stay applied.
        strip_anchor_if_marker_run(&mut sequence, pending_is_marker_run);
    }
    let fostered_note_segment = fostered_note_segment_before_div(output, next, &sequence);
    if scope_open_at_start
        && !fostered_note_segment
        && matches!(
            output.last(),
            Some(
                Element::Table(_)
                    | Element::BibliographyBlock { .. }
                    | Element::Module(_)
            )
        )
    {
        if wrap_crossed_head {
            // PR #1256's crossed-head wrap (above) already produced the
            // paragraph; strip a leading break inside it but do not
            // re-wrap (item 80: the combination is live-verified — live
            // emits a single <p>).
            strip_leading_line_break(&mut sequence);
        } else if at_explicit_list && sequence_has_formed_format(&sequence) {
            // Formed head after a table/bib foster (plain-item bold cross):
            // live keeps the opener-line break inside the styled segment and
            // wraps the run (`span-table-cross-plain` family). The trim above
            // now stops at the format segment, so only scope-level breaks go.
            // Anchor never styles these heads (live `anchor-table-cross-plain`
            // is bare strong); span/size stay applied.
            strip_leading_line_break(&mut sequence);
            strip_anchor_containers(&mut sequence);
            sequence = vec![Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                sequence,
                AttributeMap::new(),
            )))];
        } else {
            strip_leading_line_break(&mut sequence);
            // fw92: a bare-marker run before a non-warranting explicit list
            // stays bare on live (`span-table-cross-div-noscopeclose`);
            // ordinary content still wraps here as before.
            let bare_anchor_after_table_before_deflist =
                matches!(output.last(), Some(Element::Table(_)))
                    && matches!(next, Some(Element::DefinitionList(_)))
                    && active.anchor_position().is_some();
            let wraps = sequence_has_content(&sequence)
                && !bare_anchor_after_table_before_deflist
                && !(at_explicit_list && pending_is_marker_run && !crossed_head_warrants);
            if wraps {
                sequence = vec![Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    sequence,
                    AttributeMap::new(),
                )))];
                if pending_is_marker_run {
                    strip_anchor_containers(&mut sequence);
                }
            }
        }
    } else if content_led_marker_head && !sequence.is_empty() {
        // Content-led rejected head before a warranting explicit list with no
        // table foster: live p-wraps it exactly like a marker-first head
        // (`span-cross-align-notable` family). Scope styling is kept — live
        // keeps the span/size/anchor wrapper on content-led heads.
        sequence = vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            sequence,
            AttributeMap::new(),
        )))];
    }
    // A pre-list inline chunk cut by an explicit list re-joins a
    // just-flushed paragraph on live, and a chunk with no preceding
    // paragraph becomes a fresh paragraph: live renders the pre-list
    // segment of a stopped format pair as
    // `<p><span underline>a<br></span></p><ul>…` with no inline scope
    // open (and as `<p>x<br><span underline>a<br></span></p>` when the chunk
    // continues an open paragraph cut by the list). The same wrap holds
    // when the only open scopes are span/size (item 90(ii)): live puts
    // `<p>` around the span/size pre-list segment
    // (`<p><span><span underline>a<br></span></span></p>`, and
    // `<p>x <span>…</span></p>` for the prefixed shape). Anchor and other
    // scopes keep the bare behaviour here (anchor pre-segment placement is
    // item 60). Gated to the segmentation shape (an inline-format segment
    // in the pending run) at an explicit list boundary; a chunk flushed
    // after a non-paragraph block (post-list content) stays bare, and
    // ordinary inline content parked at a root boundary keeps the
    // bare-append behaviour.
    let formed_chunk_wraps = next.is_some_and(|next| {
        matches!(
            next,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        ) && formed_chunk_wraps(next)
    });
    let pending_has_span_format = pending_has_span_content && crossed_head_warrants;
    if at_explicit_list
        && (pending_has_format || pending_has_span_format)
        && sequence_has_inline_content(&sequence)
        && sequence.iter().all(Element::paragraph_safe)
        && formed_chunk_wraps
        && !active.bare_lead_into_final_list
        && (has_inline_scope || active.format_crosses_explicit_list)
    {
        if group_flushed
            && let Some(Element::Container(paragraph)) = output.last_mut()
            && paragraph.ctype() == ContainerType::Paragraph
        {
            for elem in sequence {
                paragraph_tail_deep_scope_sibling_merge(paragraph, elem);
            }
            return PendingFlushOutcome {
                flushed: true,
                loose_split_paragraph,
            };
        }
        if output.is_empty()
            && !scope_open_at_start
            && !sequence_has_chunk_prefix_marker(&sequence)
        {
            sequence = vec![Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                sequence,
                AttributeMap::new(),
            )))];
        }
    }
    let scope_continues =
        scope_before.is_some() && scope_before == active.outer_active_position();
    append_root_sequence(output, &mut sequence, scope_continues);
    if keep_dying_heading_wrapper {
        active.sync_chain_to_istack();
    }
    PendingFlushOutcome {
        flushed: true,
        loose_split_paragraph,
    }
}

fn strip_leading_line_break(elements: &mut Vec<Element<'_>>) -> bool {
    match elements.first_mut() {
        Some(Element::LineBreak) => {
            elements.remove(0);
            true
        }
        Some(Element::Container(container)) => {
            // A formed or stopped format segment owns its breaks; live keeps
            // the opener-line break inside the styled head (`span-table-cross-
            // plain` family), so the table-foster trim stops above it.
            if format_kind_of(container.ctype()).is_some() {
                false
            } else {
                strip_leading_line_break(container.elements_mut())
            }
        }
        Some(Element::Color(color)) => {
            let ColorElement { elements, .. } = color.as_mut();
            strip_leading_line_break(elements)
        }
        _ => false,
    }
}

fn sequence_has_content(elements: &[Element<'_>]) -> bool {
    elements.iter().any(|element| match element {
        Element::LineBreak | Element::LineBreaks(_) => false,
        Element::Container(container) => sequence_has_content(container.elements()),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            sequence_has_content(elements)
        }
        Element::Text(text) => !text.is_empty(),
        _ => true,
    })
}

fn sequence_has_inline_content(elements: &[Element<'_>]) -> bool {
    elements.iter().any(|element| match element {
        Element::LineBreak | Element::LineBreaks(_) | Element::Partial(_) => false,
        Element::Container(container) => !container.elements().is_empty(),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            !elements.is_empty()
        }
        _ => true,
    })
}

fn strip_anchor_if_marker_run(
    sequence: &mut Vec<Element<'_>>,
    pending_is_marker_run: bool,
) {
    if pending_is_marker_run {
        strip_anchor_containers(sequence);
    }
}

fn append_root_sequence<'t>(
    output: &mut Vec<Element<'t>>,
    sequence: &mut Vec<Element<'t>>,
    scope_continues: bool,
) {
    let mergeable = scope_continues
        && matches!(
            (output.last(), sequence.first()),
            (Some(previous), Some(next)) if same_scope_wrapper(previous, next)
        );
    // A paragraph-wrapped break-only span or anchor/color segment and the
    // scope continuation that follows are one segment on live; when the
    // next lowered sequence starts with a bare wrapper with the same scope
    // wrapper as the paragraph tail, merge into the tail (l2 break
    // ownership). Anchor and color tails count like container tails: live
    // keeps a stopped pair's pre segment inside the anchor's first
    // paragraph (`<p><a><br><span underline>a<br></span></a></p>`), and the
    // anchor wrapper is `Element::Anchor`, not a container.
    let paragraph_tail_merge = scope_continues
        && matches!(
            output.last(),
            Some(Element::Container(paragraph)) if paragraph.ctype() == ContainerType::Paragraph
        )
        && output.last().is_some_and(|previous| {
            let Element::Container(paragraph) = previous else {
                unreachable!();
            };
            paragraph.elements().last().is_some_and(|tail| {
                // A content-bearing tail ends its chunk on live (heading
                // wrapper copies stay separate); only a break-only segment
                // is a piece of the continuing scope. Two item-60
                // extensions for anchor tails: a fused opener
                // (`[[a]]##red|`) leaves its first-paragraph anchor with
                // only a `WikidotEmptyInlineOwner` partial — that renders
                // empty and is likewise a piece of the continuing scope —
                // and an anchor tail carrying plain content before the
                // segmentation boundary (`[[a]]x##red|`) continues into
                // the styled pre segment inside the same anchor on live
                // (`<p><a>x<span>a<br></span></a></p>`), unlike container
                // or color tails where content still ends the chunk.
                let tail_elements: &[Element<'t>] = match tail {
                    Element::Container(tail_container) => tail_container.elements(),
                    Element::Anchor { elements, .. } => elements,
                    Element::Color(color) => {
                        let ColorElement { elements, .. } = color.as_ref();
                        elements
                    }
                    _ => return false,
                };
                let is_break_or_empty_owner = |element: &Element<'_>| {
                    matches!(
                        element,
                        Element::LineBreak
                            | Element::LineBreaks(_)
                            | Element::Partial(
                                PartialElement::WikidotEmptyInlineOwner
                                    | PartialElement::WikidotEmptyRawSpan
                            )
                    )
                };
                if !tail_elements.iter().all(is_break_or_empty_owner)
                    && !matches!(tail, Element::Anchor { .. })
                {
                    return false;
                }
                sequence
                    .first()
                    .is_some_and(|next| same_scope_wrapper(tail, next))
            })
        });
    if mergeable {
        let next = sequence.remove(0);
        let previous = output.last_mut().expect("mergeable checked above");
        scope_sibling_merge(previous, next);
    } else if paragraph_tail_merge {
        let next = sequence.remove(0);
        let previous = output.last_mut().expect("paragraph tail checked above");
        paragraph_tail_scope_sibling_merge(previous, next);
    }
    output.append(sequence);
}

/// Whether a paragraph tail wrapper is a piece of the scope continuing into
/// `next`: a break-only (or empty-owner-only) segment, or — for anchor
/// tails only (item 60) — a segment carrying plain content before the
/// segmentation boundary. See the `paragraph_tail_merge` predicate in
/// `append_root_sequence` for the root-side rule.
fn paragraph_scope_tail_continues<'t>(tail: &Element<'t>, next: &Element<'t>) -> bool {
    if !same_scope_wrapper(tail, next) {
        return false;
    }
    let tail_elements: &[Element<'t>] = match tail {
        Element::Container(tail_container) => tail_container.elements(),
        Element::Anchor { elements, .. } => elements,
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            elements
        }
        _ => unreachable!(),
    };
    let is_break_or_empty_owner = |element: &Element<'_>| {
        matches!(
            element,
            Element::LineBreak
                | Element::LineBreaks(_)
                | Element::Partial(
                    PartialElement::WikidotEmptyInlineOwner
                        | PartialElement::WikidotEmptyRawSpan
                )
        )
    };
    if tail_elements.iter().all(is_break_or_empty_owner) {
        return true;
    }
    matches!(tail, Element::Anchor { .. })
}

/// Whether a frame child is a scope chunk that live joins into a preceding
/// paragraph across a quote/div row break: an anchor, a color scope, or an
/// inline-scope container (span/size/format). R-bq-para-join probes cover
/// anchor (every carried format), span, size, and bare format heads;
/// monospace/super/sub ride the same predicate unprobed.
fn is_joinable_prelist_scope_chunk(element: &Element<'_>) -> bool {
    match element {
        Element::Anchor { .. } | Element::Color { .. } => true,
        Element::Container(container) => is_inline_scope_ctype(container.ctype()),
        _ => false,
    }
}

/// Splice a scope chunk into a preceding paragraph with the row break live
/// keeps between them. The chunk keeps its block-chunk-prefix marker when it
/// has one: the tree-wide rewrite later strips it to a bare inner with
/// paragraph context.
fn join_scope_chunk_into_paragraph<'t>(previous: &mut Element<'t>, next: Element<'t>) {
    let Element::Container(paragraph) = previous else {
        return;
    };
    let ends_with_break = paragraph
        .elements()
        .last()
        .is_some_and(|tail| matches!(tail, Element::LineBreak | Element::LineBreaks(_)));
    if !ends_with_break {
        paragraph.elements_mut().push(Element::LineBreak);
    }
    paragraph.elements_mut().push(next);
}

fn prelist_inline_element(element: &Element<'_>) -> bool {
    match element {
        Element::Text(_) | Element::LineBreak | Element::LineBreaks(_) => true,
        Element::Anchor { .. } | Element::Color { .. } => true,
        Element::Container(container) => {
            container.ctype() != ContainerType::Paragraph && element.paragraph_safe()
        }
        _ => false,
    }
}

fn trim_prelist_scope_tail_space(element: &mut Element<'_>) {
    let children = match element {
        Element::Container(container) => container.elements_mut(),
        Element::Anchor { elements, .. } => elements,
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_mut();
            elements
        }
        _ => return,
    };
    while matches!(
        children.last(),
        Some(Element::Text(text)) if text.trim().is_empty()
    ) {
        children.pop();
    }
    if let Some(last) = children.last_mut() {
        trim_prelist_scope_tail_space(last);
    }
}

/// Whether an explicit list cut short a format in this element. A color holds
/// no such mark, but the list reopens it.
fn contains_format_cut_by_list(element: &Element<'_>) -> bool {
    stopped_pre_segment(element)
        || match element {
            Element::Container(container) => {
                container
                    .attributes()
                    .get()
                    .contains_key(WIKIDOT_BLOCK_CHUNK_PREFIX_MARKER)
                    || container.elements().iter().any(contains_format_cut_by_list)
            }
            Element::Anchor { elements, .. } => {
                elements.iter().any(contains_format_cut_by_list)
            }
            _ => false,
        }
}

fn list_has_color(element: &Element<'_>) -> bool {
    let Element::List { items, .. } = element else {
        return false;
    };
    items.iter().any(|item| match item {
        ListItem::Elements { elements, .. } => {
            subtree_has_color(elements) || elements.iter().any(list_has_color)
        }
        ListItem::SubList { element } => list_has_color(element),
    })
}

fn merge_frame_prelist_chunks<'t>(children: &mut Vec<Element<'t>>) {
    let is_explicit_block_list = |element: &Element<'_>| {
        matches!(
            element,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        )
    };
    let initem_close_segment = !children.is_empty()
        && matches!(&children[0], Element::Container(container)
            if format_kind_of(container.ctype()).is_some()
                && !container
                    .attributes()
                    .get()
                    .contains_key(WIKIDOT_BLOCK_CHUNK_PREFIX_MARKER)
                && !container
                    .attributes()
                    .get()
                    .contains_key(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER));
    if let Some(list_index) = children.iter().position(is_explicit_block_list)
        && list_index > 0
        // A break after the format shows it closed before the list.
        && !matches!(
            children[list_index - 1],
            Element::LineBreak | Element::LineBreaks(_)
        )
        && (list_has_color(&children[list_index])
            || children[..list_index]
                .iter()
                .any(contains_format_cut_by_list))
        && children[..list_index].iter().all(prelist_inline_element)
        && sequence_contains_format_container(&children[..list_index])
        && sequence_has_inline_content(&children[..list_index])
        && !initem_close_segment
    {
        let mut chunk: Vec<Element<'t>> = children.drain(..list_index).collect();
        let Some(last) = chunk.last_mut() else {
            unreachable!();
        };
        trim_prelist_scope_tail_space(last);
        children.insert(
            0,
            Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                chunk,
                AttributeMap::new(),
            ))),
        );
        return;
    }
    let mut index = 0;
    while index + 2 < children.len() {
        let paragraph_tail = matches!(&children[index], Element::Container(paragraph)
            if paragraph.ctype() == ContainerType::Paragraph)
            && matches!(&children[index], Element::Container(paragraph)
                if paragraph.elements().last().is_some());
        let mergeable = paragraph_tail
            && is_explicit_block_list(&children[index + 2])
            && matches!(&children[index], Element::Container(paragraph)
                if paragraph.elements().last().is_some_and(|tail| paragraph_scope_tail_continues(tail, &children[index + 1])));
        if mergeable {
            let next = children.remove(index + 1);
            paragraph_tail_scope_sibling_merge(&mut children[index], next);
        } else {
            // R-bq-para-join: a text row followed by a row carrying a scope
            // chunk cut by an explicit list renders one paragraph on live
            // (row break between), for any preceding-row content and any
            // carried scope (anchor/span/size/format). Row assembly splits
            // them — the scope chunk is paragraph-unsafe — so splice the
            // chunk into the paragraph here. Same-scope tails belong to the
            // arm above; this arm is the cross-scope join.
            let joinable = paragraph_tail
                && is_explicit_block_list(&children[index + 2])
                && is_joinable_prelist_scope_chunk(&children[index + 1])
                && matches!(&children[index], Element::Container(paragraph)
                    if paragraph.elements().last().is_some_and(|tail| !same_scope_wrapper(tail, &children[index + 1])));
            if joinable {
                let next = children.remove(index + 1);
                join_scope_chunk_into_paragraph(&mut children[index], next);
            }
        }
        index += 1;
    }
}

fn paragraph_tail_scope_sibling_merge<'t>(
    previous: &mut Element<'t>,
    next: Element<'t>,
) -> bool {
    let Element::Container(paragraph) = previous else {
        return false;
    };
    let Some(tail) = paragraph.elements_mut().last_mut() else {
        return false;
    };
    scope_sibling_merge(tail, next)
}

fn deep_scope_sibling_merge<'t>(
    previous: &mut Element<'t>,
    next: Element<'t>,
) -> Result<(), Box<Element<'t>>> {
    if !same_scope_wrapper(previous, &next) {
        return Err(Box::new(next));
    }
    let next_children = match next {
        Element::Container(c) => Vec::from(*c),
        Element::Anchor { elements, .. } => *elements,
        Element::Color(color) => {
            let ColorElement { elements, .. } = *color;
            elements
        }
        _ => unreachable!(),
    };
    let prev_children = match previous {
        Element::Container(c) => c.elements_mut(),
        Element::Anchor { elements, .. } => elements,
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_mut();
            elements
        }
        _ => unreachable!(),
    };
    for child in next_children {
        if let Some(last) = prev_children.last_mut()
            && same_scope_wrapper(last, &child)
        {
            let _ = deep_scope_sibling_merge(last, child);
        } else {
            prev_children.push(child);
        }
    }
    Ok(())
}

fn paragraph_tail_deep_scope_sibling_merge<'t>(
    paragraph: &mut Container<'t>,
    next: Element<'t>,
) {
    if let Some(tail) = paragraph.elements_mut().last_mut() {
        if let Err(elem) = deep_scope_sibling_merge(tail, next) {
            paragraph.elements_mut().push(*elem);
        }
    } else {
        paragraph.elements_mut().push(next);
    }
}

fn flush_paragraph_group<'t>(
    output: &mut Vec<Element<'t>>,
    paragraph_group: &mut Option<ParagraphGroup<'t>>,
    keep_trailing_space: bool,
) {
    let Some(ParagraphGroup {
        wrapped,
        attributes,
        mut elements,
        ends_with_scored_span,
        ends_at_advanced_table,
        ..
    }) = paragraph_group.take()
    else {
        return;
    };
    // Live Wikidot does not wrap a run whose last content is a scored span:
    // `[[span_]]x[[/span]]` renders as a bare `<span>x</span>`, while a run
    // that continues after the span (even a trailing space) is wrapped.
    // Captured 2026-11-05 against PagePreview. An advanced table is the one
    // block rule that inserts a blank line in front of itself, so the span
    // chunk before it does get its paragraph wrapper.
    let is_centered_paragraph = attributes.get().contains_key("style");
    let wrapped = wrapped
        && (is_centered_paragraph || !(ends_with_scored_span && !ends_at_advanced_table));
    let keep_empty = attributes
        .get()
        .contains_key(WIKIDOT_CENTERED_RUN_PARAGRAPH_MARKER)
        || attributes
            .get()
            .contains_key(WIKIDOT_CONTROL_ONLY_PARAGRAPH_MARKER);
    if elements.is_empty() && !keep_empty {
        return;
    }
    eject_segment_trailing_space(&mut elements);
    if !keep_trailing_space {
        strip_trailing_run_before_newline_tail(&mut elements);
    }
    if elements.is_empty() && !keep_empty {
        return;
    }
    if wrapped {
        output.push(Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            elements,
            attributes,
        ))));
    } else if output.last().is_some_and(|previous| {
        elements
            .first()
            .is_some_and(|first| same_scope_wrapper(previous, first))
    }) {
        let first = elements.remove(0);
        let previous = output.last_mut().expect("merge checked above");
        scope_sibling_merge(previous, first);
        output.extend(elements);
    } else {
        output.extend(elements);
    }
}

fn collect_valid_pairs(
    elements: &[Element<'_>],
    ordinal: &mut usize,
    pending: &mut PendingScopes,
    valid: &mut BTreeSet<usize>,
    bibliographies: Option<&BibliographyList<'_>>,
    inside_bibliography: bool,
) {
    for element in elements {
        match element {
            Element::Partial(PartialElement::InlineSizeOpen(..)) => {
                pending.open(ScopeClass::Size, ordinal);
            }
            Element::Partial(PartialElement::InlineSizeClose(source)) => {
                pending.close(ScopeClass::Size, ordinal, valid, source.is_empty());
            }
            Element::Partial(PartialElement::InlineSpanOpen(attributes, ..))
                if attributes
                    .get()
                    .contains_key(WIKIDOT_SPAN_BORROWS_CLOSER_MARKER) =>
            {
                valid.insert(*ordinal);
                *ordinal += 1;
            }
            Element::Partial(PartialElement::InlineSpanOpen(attributes, ..)) => {
                let scored = attributes.get().contains_key("data-ftml-score-span");
                pending.open_with_scored(ScopeClass::Span, ordinal, scored);
            }
            Element::Partial(PartialElement::InlineSpanClose(source)) => {
                pending.close(ScopeClass::Span, ordinal, valid, source.is_empty());
            }
            Element::Partial(PartialElement::InlineFormatOpen(kind)) => {
                pending.open(ScopeClass::Format(format_class_index(*kind)), ordinal);
            }
            Element::Partial(PartialElement::InlineFormatClose(kind)) => {
                pending.close(
                    ScopeClass::Format(format_class_index(*kind)),
                    ordinal,
                    valid,
                    false,
                );
            }
            Element::Partial(PartialElement::InlineColorOpen(..)) => {
                pending.open(ScopeClass::Color, ordinal);
            }
            Element::Partial(PartialElement::InlineColorClose) => {
                pending.close(ScopeClass::Color, ordinal, valid, false);
            }
            Element::Partial(PartialElement::InlineAnchorOpen(..)) => {
                pending.open(ScopeClass::Anchor, ordinal);
            }
            Element::Partial(PartialElement::InlineAnchorClose(source)) => {
                pending.close(ScopeClass::Anchor, ordinal, valid, source.is_empty());
            }
            Element::BibliographyBlock { index, .. }
                if !inside_bibliography && bibliographies.is_some() =>
            {
                if let Some(bibliography) = bibliographies
                    .expect("checked above")
                    .get_bibliography_opt(*index)
                {
                    for (_, items) in bibliography.slice() {
                        collect_valid_pairs(
                            items,
                            ordinal,
                            pending,
                            valid,
                            bibliographies,
                            true,
                        );
                    }
                }
            }
            Element::Partial(PartialElement::WikidotBlockClose(_))
                if inside_bibliography =>
            {
                pending.abandon_delimiter_scopes();
            }
            _ => {
                let mut visit = |children: &[Element<'_>]| {
                    collect_valid_pairs(
                        children,
                        ordinal,
                        pending,
                        valid,
                        bibliographies,
                        inside_bibliography,
                    )
                };
                visit_children(element, &mut visit);
            }
        }
    }
}

struct LowerSeqFlags {
    root_structural_boundary: bool,
    segment: bool,
    bare_root: bool,
    after_collapsible: bool,
    after_table: bool,
    after_closed_block: bool,
}

fn paragraph_ends_with_unmatched_close(elements: &[Element<'_>]) -> Option<ScopeKind> {
    let kind = match elements.last()? {
        Element::Partial(PartialElement::InlineAnchorClose(_)) => ScopeKind::Anchor,
        Element::Partial(PartialElement::InlineSpanClose(_)) => ScopeKind::Span,
        _ => return None,
    };
    let mut depth: isize = 0;
    for el in elements {
        match (kind, el) {
            (
                ScopeKind::Anchor,
                Element::Partial(PartialElement::InlineAnchorOpen(..)),
            ) => {
                depth += 1;
            }
            (
                ScopeKind::Anchor,
                Element::Partial(PartialElement::InlineAnchorClose(_)),
            ) => {
                depth -= 1;
            }
            (ScopeKind::Span, Element::Partial(PartialElement::InlineSpanOpen(..))) => {
                depth += 1;
            }
            (ScopeKind::Span, Element::Partial(PartialElement::InlineSpanClose(_))) => {
                depth -= 1;
            }
            _ => {}
        }
    }
    (depth < 0).then_some(kind)
}

struct SequenceLoweringState<'t> {
    output: Vec<Element<'t>>,
    run: Vec<Element<'t>>,
    run_has_content: bool,
    saw_table_block: bool,
    stopped_anchor_commit: bool,
    saw_block: bool,
    effects: SequenceEffects,
    last_run_outer_scope: RunMergeState,
    preserve_space_before_footnote: bool,
    opened_unscored_in_sequence: bool,
    prev_plain_span_close: bool,
}

impl<'t> SequenceLoweringState<'t> {
    fn new(capacity: usize, bare_root: bool) -> Self {
        Self {
            output: Vec::with_capacity(capacity),
            run: Vec::new(),
            run_has_content: false,
            saw_table_block: false,
            stopped_anchor_commit: false,
            saw_block: bare_root,
            effects: SequenceEffects::default(),
            last_run_outer_scope: RunMergeState::default(),
            preserve_space_before_footnote: false,
            opened_unscored_in_sequence: false,
            prev_plain_span_close: false,
        }
    }
}

fn move_leading_space_out_of_scope<'t>(
    state: &mut SequenceLoweringState<'t>,
    active: &mut ActiveScopes<'t>,
    element: &mut Element<'t>,
) -> bool {
    let floor = active.innermost_scope_keeping_leading_space();
    let starts_with_space = matches!(
        element,
        Element::Text(text) if text.starts_with([' ', '\t'])
    );
    if !starts_with_space {
        return false;
    }
    let Element::Text(text) = mem::replace(element, Element::LineBreak) else {
        unreachable!("text element checked above")
    };
    let source_text: &str = &text;
    let rest = source_text.trim_start_matches([' ', '\t']);
    let ws_len = source_text.len() - rest.len();
    let whitespace = source_text[..ws_len].to_owned();
    let remainder = rest.to_owned();
    drop(text);
    let saved_tail = active.active_tail;
    let saved_next = floor.and_then(|f| active.scopes[f].next_active);
    match floor {
        Some(f) => {
            active.scopes[f].next_active = None;
            active.active_tail = Some(f);
        }
        None => active.active_tail = None,
    }
    state.run.push(Element::Text(Cow::Owned(whitespace)));
    flush_run(
        &mut state.output,
        &mut state.run,
        active,
        &mut state.last_run_outer_scope,
    );
    if let Some(f) = floor {
        active.scopes[f].next_active = saved_next;
    }
    active.active_tail = saved_tail;
    if remainder.is_empty() {
        return true;
    }
    *element = Element::Text(Cow::Owned(remainder));
    false
}

type ElementSource<'t> = std::iter::Peekable<std::vec::IntoIter<Element<'t>>>;

#[allow(clippy::too_many_arguments)]
fn lower_inline_size_open<'t>(
    state: &mut SequenceLoweringState<'t>,
    source: &mut ElementSource<'t>,
    valid: &BTreeSet<usize>,
    ordinal: &mut usize,
    active: &mut ActiveScopes<'t>,
    style: Cow<'t, str>,
    head_source: Cow<'t, str>,
    empty_raw_units: Option<usize>,
) {
    let at_start = state.output.is_empty() && state.run.is_empty();
    let mut new_attributes = AttributeMap::new();
    new_attributes.insert("style", style.clone());
    flush_run(
        &mut state.output,
        &mut state.run,
        active,
        &mut state.last_run_outer_scope,
    );
    let current = *ordinal;
    *ordinal += 1;
    if valid.contains(&current) {
        let leading_space =
            matches!(source.peek(), Some(Element::Text(text)) if text == " ");
        if leading_space {
            source.next();
            active.note_spaced_alloc_separator();
            hoist_span_leading_space(
                at_start,
                &mut state.output,
                &mut state.run,
                active,
                &mut state.last_run_outer_scope,
            );
        }
        active.push(
            ScopeKind::Size,
            ScopeWrapper::Container {
                ctype: ContainerType::Size,
                attributes: new_attributes,
            },
            false,
        );
        let Some(tail) = active.active_tail else {
            unreachable!();
        };
        active.scopes[tail].empty_raw_remaining_units = empty_raw_units;
        active.record_open_instance(current);
        emit_align_led_loose_opener_breaks(&state.output, source, &mut state.run, active);
    } else if !head_source.is_empty() {
        state.run.push(Element::Text(head_source));
        state.run_has_content = true;
    }
}

fn lower_inline_size_close<'t, I>(
    state: &mut SequenceLoweringState<'t>,
    source: &mut std::iter::Peekable<I>,
    valid: &BTreeSet<usize>,
    ordinal: &mut usize,
    active: &mut ActiveScopes<'t>,
    close_source: Cow<'t, str>,
) where
    I: Iterator<Item = Element<'t>>,
{
    let resolved = active.resolve_close(*ordinal, InlineTag::Span);
    let empty = !resolved.is_some_and(|position| active.scope_has_content(position))
        && state.run.is_empty();
    let self_qualified = resolved.is_some_and(|position| {
        matches!(
            active.scopes[position].kind,
            ScopeKind::Span | ScopeKind::Size
        ) && active.scopes[position].spaced_alloc.qualified()
    });
    if empty
        && !self_qualified
        && let Some(position) = resolved
        && matches!(
            active.scopes[position].kind,
            ScopeKind::Span | ScopeKind::Size
        )
    {
        active.note_closed_empty_unit(position, &mut state.output);
    }
    let qualified_empty_body = self_qualified
        && !resolved.is_some_and(|position| active.scope_has_content(position));
    let trailing_space =
        matches!(state.run.last(), Some(Element::Text(text)) if text == " ");
    let trailing_break = matches!(state.run.last(), Some(Element::LineBreak));
    let next_starts_with_space = matches!(
        source.peek(),
        Some(Element::Text(text)) if text.starts_with(' ')
    );
    let next_is_break = matches!(
        source.peek(),
        Some(Element::LineBreak | Element::LineBreaks(_))
    );
    if valid.contains(ordinal)
        && resolved.is_some_and(|position| active.has_anchor_above(position))
    {
        active.pop_istack_through_anchor();
        *ordinal += 1;
        return;
    }
    let current = *ordinal;
    *ordinal += 1;
    if valid.contains(&current) {
        if trailing_space {
            state.run.pop();
        }
        flush_close_run(
            &mut state.output,
            &mut state.run,
            active,
            &mut state.last_run_outer_scope,
            &mut state.run_has_content,
        );
        let mut self_container_retained = false;
        if self_qualified && let Some(position) = resolved {
            let wrapper = active.scopes[position].wrapper.clone();
            self_container_retained =
                retain_tail_scope_container(&mut state.output, &wrapper);
        }
        let hoisted_trailing_space =
            matches!(state.output.last(), Some(Element::Text(text)) if text == " ");
        let (last_is_space, rest_ends_with_space, rest_has_content) =
            match state.output.split_last() {
                Some((Element::Text(text), rest)) if text == " " => (
                    true,
                    elements_end_with_space(rest),
                    rest.iter().any(element_has_real_content),
                ),
                _ => (false, false, false),
            };
        let keep_empty_space_in_inline = source.peek().is_none()
            && rest_has_content
            && active
                .istack
                .iter()
                .any(|entry| matches!(entry, IstEntry::Inline { .. }));
        let keep_empty_space = empty
            && last_is_space
            && !next_starts_with_space
            && !rest_ends_with_space
            && (!matches!(
                source.peek(),
                None | Some(Element::LineBreak | Element::LineBreaks(_))
            ) || keep_empty_space_in_inline);
        if keep_empty_space && keep_empty_space_in_inline {
            active.preserved_trailing_space_in_inline = true;
        }
        if !keep_empty_space {
            trim_trailing_space(&mut state.output);
        }
        if resolved.is_none() && active.early_closed_size_closers > 0 {
            active.early_closed_size_closers -= 1;
        } else if resolved.is_some() || active.has_active_scope() {
            active.tidy_close(InlineTag::Span);
        }
        if (trailing_space || hoisted_trailing_space)
            && !next_starts_with_space
            && !next_is_break
            && !empty
            && !qualified_empty_body
        {
            if source.peek().is_some() {
                state.run.push(text!(" "));
                state.run_has_content = true;
                state.preserve_space_before_footnote |=
                    matches!(source.peek(), Some(Element::Footnote(_)));
            } else if active.hoist_trailing_space_at_end {
                active.hoisted_trailing_space_out = true;
            }
        }
        if trailing_break
            && !next_starts_with_space
            && !next_is_break
            && !empty
            && !qualified_empty_body
            && source.peek().is_some()
            && (!state.saw_block || state.saw_table_block)
        {
            state.output.push(text!(" "));
        }
        if self_qualified
            && !self_container_retained
            && !resolved.is_some_and(|position| active.scope_has_content(position))
            && let Some(position) = resolved
            && let ScopeWrapper::Container { ctype, attributes } =
                &active.scopes[position].wrapper
        {
            let mut container = Container::new(*ctype, Vec::new(), attributes.clone());
            container.set_internal_flag(WikidotInternalFlags::RETAIN_EMPTY_SPAN);
            state.run.push(Element::Container(Box::new(container)));
            flush_run(
                &mut state.output,
                &mut state.run,
                active,
                &mut state.last_run_outer_scope,
            );
        }
    } else {
        if !close_source.trim().is_empty() {
            state.run_has_content = true;
        }
        state.run.push(Element::Text(close_source));
    }
}

#[allow(clippy::too_many_arguments)]
fn lower_inline_span_open<'t>(
    state: &mut SequenceLoweringState<'t>,
    source: &mut ElementSource<'t>,
    valid: &BTreeSet<usize>,
    ordinal: &mut usize,
    active: &mut ActiveScopes<'t>,
    trim_next_break: &mut bool,
    mut attributes: AttributeMap<'t>,
    head_source: Cow<'t, str>,
    body_separator: bool,
) {
    let at_start = state.output.is_empty() && state.run.is_empty();
    let scored = attributes.remove("data-ftml-score-span").is_some();
    let keep_preceding_break = attributes
        .remove(WIKIDOT_SCORE_KEEP_PRECEDING_BREAK_ATTRIBUTE)
        .is_some();
    let keep_closing_break = attributes
        .remove(WIKIDOT_SCORE_KEEP_CLOSING_BREAK_ATTRIBUTE)
        .is_some();
    let definition_term_nested = attributes
        .remove(WIKIDOT_DEFINITION_TERM_NESTED_SPAN_MARKER)
        .is_some();
    let _ = attributes.remove(WIKIDOT_SPAN_BORROWS_CLOSER_MARKER);
    let _ = attributes
        .remove(WIKIDOT_SCORE_SPAN_UNWRAPPED_ATTRIBUTE)
        .is_some();
    let _ = attributes.remove(WIKIDOT_SCORE_BARE_AFTER_BLOCK_ATTRIBUTE);
    let keep_breaks_after_plain_span = state.prev_plain_span_close
        && state
            .run
            .iter()
            .all(|item| matches!(item, Element::LineBreak | Element::LineBreaks(_)));
    state.prev_plain_span_close = false;
    if scored && !keep_breaks_after_plain_span {
        let mut popped = false;
        while matches!(
            state.run.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) {
            state.run.pop();
            popped = true;
        }
        if keep_preceding_break && popped {
            state.run.push(Element::LineBreak);
        }
    }
    let crossed_paragraph_break = state
        .run
        .iter()
        .try_fold(0u32, |total, element| match element {
            Element::LineBreak => Some(total + 1),
            Element::LineBreaks(_) => Some(total),
            _ => None,
        })
        .is_some_and(|total| total >= 2);
    let superseded = if crossed_paragraph_break {
        active.identical_scope_positions(
            ScopeKind::Span,
            ContainerType::Span,
            &attributes,
            scored,
        )
    } else {
        Vec::new()
    };
    flush_run(
        &mut state.output,
        &mut state.run,
        active,
        &mut state.last_run_outer_scope,
    );
    let current = *ordinal;
    *ordinal += 1;
    if valid.contains(&current) {
        for position in superseded {
            if active.active_positions().contains(&position) {
                active.kill_scope(position);
            }
        }
        if body_separator {
            state.run.push(text!(" "));
            flush_run(
                &mut state.output,
                &mut state.run,
                active,
                &mut state.last_run_outer_scope,
            );
        }
        let leading_space =
            matches!(source.peek(), Some(Element::Text(text)) if text == " ");
        if leading_space {
            source.next();
            active.note_spaced_alloc_separator();
            if !scored {
                hoist_span_leading_space(
                    at_start,
                    &mut state.output,
                    &mut state.run,
                    active,
                    &mut state.last_run_outer_scope,
                );
            }
        }
        active.push(
            ScopeKind::Span,
            ScopeWrapper::Container {
                ctype: ContainerType::Span,
                attributes,
            },
            scored,
        );
        if let Some(tail) = active.active_tail {
            active.scopes[tail].definition_term_nested = definition_term_nested;
            active.scopes[tail].keep_closing_break = keep_closing_break;
        }
        active.record_open_instance(current);
        if scored {
            state.effects.scored_span_opened_at_start |=
                at_start && !state.opened_unscored_in_sequence;
            *trim_next_break = true;
        } else {
            state.opened_unscored_in_sequence = true;
            if !body_separator {
                emit_align_led_loose_opener_breaks(
                    &state.output,
                    source,
                    &mut state.run,
                    active,
                );
            }
        }
    } else if !scored && !head_source.is_empty() {
        state.run.push(Element::Text(head_source));
        state.run_has_content = true;
    }
}

fn lower_inline_span_close<'t, I>(
    state: &mut SequenceLoweringState<'t>,
    source: &mut std::iter::Peekable<I>,
    valid: &BTreeSet<usize>,
    ordinal: &mut usize,
    active: &mut ActiveScopes<'t>,
    trim_next_break: &mut bool,
    close_source: Cow<'t, str>,
) where
    I: Iterator<Item = Element<'t>>,
{
    let current = *ordinal;
    *ordinal += 1;
    if !valid.contains(&current) {
        if !close_source.trim().is_empty() {
            state.run_has_content = true;
        }
        state.run.push(Element::Text(close_source));
        return;
    }
    let resolved = active.resolve_close(current, InlineTag::Span);
    let crosses_barrier = match active.wrap_suppression {
        ScopeWrapSuppression::Inactive => false,
        ScopeWrapSuppression::BeforeOrdinal(watermark) => {
            resolved.is_none_or(|position| position < watermark)
        }
    };
    if crosses_barrier {
        if let Some(position) = active.pop_pending_above_heading_wrapper() {
            active.kill_scope(position);
        }
        return;
    }
    let outer_scored_span_close =
        resolved.is_none() && active.nested_scored_span_closers > 0;
    if outer_scored_span_close {
        active.nested_scored_span_closers -= 1;
    }
    let scored = resolved.is_some_and(|position| active.scope_is_scored(position))
        || outer_scored_span_close;
    let closed_at_start = state.output.is_empty() && state.run.is_empty();
    let empty = !resolved.is_some_and(|position| active.scope_has_content(position))
        && state.run.is_empty();
    let empty_id_attributes = if empty || closed_at_start {
        resolved.and_then(|position| {
            let scope = &active.scopes[position];
            match &scope.wrapper {
                ScopeWrapper::Container {
                    ctype: ContainerType::Span,
                    attributes,
                } if attributes.get().contains_key("id") => Some(attributes.clone()),
                _ => None,
            }
        })
    } else {
        None
    };
    let self_qualified = resolved.is_some_and(|position| {
        matches!(
            active.scopes[position].kind,
            ScopeKind::Span | ScopeKind::Size
        ) && active.scopes[position].spaced_alloc.qualified()
    });
    let qualified_empty_body = self_qualified
        && !resolved.is_some_and(|position| active.scope_has_content(position));
    if empty
        && !self_qualified
        && empty_id_attributes.is_none()
        && let Some(position) = resolved
        && matches!(
            active.scopes[position].kind,
            ScopeKind::Span | ScopeKind::Size
        )
    {
        active.note_closed_empty_unit(position, &mut state.output);
    }
    let trailing_space =
        !scored && matches!(state.run.last(), Some(Element::Text(text)) if text == " ");
    let trailing_break = !scored && matches!(state.run.last(), Some(Element::LineBreak));
    let next_starts_with_space = matches!(
        source.peek(),
        Some(Element::Text(text)) if text.starts_with(' ')
    );
    if resolved.is_some_and(|position| active.has_anchor_above(position)) {
        active.pop_istack_through_anchor();
        return;
    }
    if scored
        && !resolved.is_some_and(|position| active.scopes[position].keep_closing_break)
    {
        while matches!(
            state.run.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) {
            state.run.pop();
        }
    } else if trailing_space && next_starts_with_space {
        state.run.pop();
    }
    flush_close_run(
        &mut state.output,
        &mut state.run,
        active,
        &mut state.last_run_outer_scope,
        &mut state.run_has_content,
    );
    let mut self_container_retained = false;
    if self_qualified && let Some(position) = resolved {
        let wrapper = active.scopes[position].wrapper.clone();
        self_container_retained =
            retain_tail_scope_container(&mut state.output, &wrapper);
    }
    let preserve_empty_owner_space = empty
        && !scored
        && matches!(source.peek(), Some(Element::Footnote(_)))
        && sequence_starts_with_repeated_list_marker(&state.output, &state.run)
        && sequence_ends_with_space(&state.output, &state.run);
    let hoisted_trailing_space =
        matches!(state.output.last(), Some(Element::Text(text)) if text == " ");
    let (last_is_space, rest_ends_with_space, rest_has_content) =
        match state.output.split_last() {
            Some((Element::Text(text), rest)) if text == " " => (
                true,
                elements_end_with_space(rest),
                rest.iter().any(element_has_real_content),
            ),
            _ => (false, false, false),
        };
    let keep_empty_space_in_inline = source.peek().is_none()
        && rest_has_content
        && active
            .istack
            .iter()
            .any(|entry| matches!(entry, IstEntry::Inline { .. }));
    let keep_empty_space = empty
        && !scored
        && last_is_space
        && !next_starts_with_space
        && !rest_ends_with_space
        && (!matches!(
            source.peek(),
            None | Some(Element::LineBreak | Element::LineBreaks(_))
        ) || keep_empty_space_in_inline);
    if keep_empty_space && keep_empty_space_in_inline {
        active.preserved_trailing_space_in_inline = true;
    }
    let retain_empty_span = empty_id_attributes.is_some();
    if empty
        && !scored
        && !preserve_empty_owner_space
        && !keep_empty_space
        && !retain_empty_span
    {
        trim_trailing_space(&mut state.output);
    }
    if !(preserve_empty_owner_space || empty && scored)
        && !keep_empty_space
        && !retain_empty_span
    {
        trim_trailing_space(&mut state.output);
    }
    if resolved.is_some() || active.has_active_scope() {
        active.tidy_close(InlineTag::Span);
    }
    if (trailing_space || hoisted_trailing_space)
        && !next_starts_with_space
        && !matches!(
            source.peek(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        )
        && !empty
        && !scored
        && !qualified_empty_body
    {
        if source.peek().is_some() {
            state.output.push(text!(" "));
        } else if active.hoist_trailing_space_at_end {
            active.hoisted_trailing_space_out = true;
        }
    }
    if trailing_break
        && !next_starts_with_space
        && !matches!(
            source.peek(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        )
        && !empty
        && !scored
        && !qualified_empty_body
        && source.peek().is_some()
        && (!state.saw_block || state.saw_table_block)
    {
        state.output.push(text!(" "));
    }
    if scored {
        state.effects.scored_span_closed = true;
        state.effects.scored_span_closed_anywhere = true;
        state.effects.scored_span_closed_at_start |= closed_at_start;
        state.effects.scored_span_content_after = false;
        *trim_next_break = true;
    } else {
        state.effects.plain_span_closed_at_end = true;
        state.prev_plain_span_close = true;
    }
    state.preserve_space_before_footnote |= preserve_empty_owner_space;
    if let Some(attributes) = empty_id_attributes {
        let mut container = Container::new(ContainerType::Span, Vec::new(), attributes);
        container.set_internal_flag(WikidotInternalFlags::RETAIN_EMPTY_SPAN);
        state.run.push(Element::Container(Box::new(container)));
        flush_run(
            &mut state.output,
            &mut state.run,
            active,
            &mut state.last_run_outer_scope,
        );
    }
    if self_qualified
        && !self_container_retained
        && !resolved.is_some_and(|position| active.scope_has_content(position))
        && let Some(position) = resolved
        && let ScopeWrapper::Container { ctype, attributes } =
            &active.scopes[position].wrapper
    {
        let mut container = Container::new(*ctype, Vec::new(), attributes.clone());
        container.set_internal_flag(WikidotInternalFlags::RETAIN_EMPTY_SPAN);
        state.run.push(Element::Container(Box::new(container)));
        flush_run(
            &mut state.output,
            &mut state.run,
            active,
            &mut state.last_run_outer_scope,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn lower_inline_anchor_open<'t>(
    state: &mut SequenceLoweringState<'t>,
    source: &mut ElementSource<'t>,
    valid: &BTreeSet<usize>,
    ordinal: &mut usize,
    active: &mut ActiveScopes<'t>,
    trim_next_break: &mut bool,
    mut attributes: AttributeMap<'t>,
    target: Option<AnchorTarget>,
) {
    if let Some(literal_source) =
        attributes.remove(WIKIDOT_LITERAL_NESTED_ANCHOR_ATTRIBUTE)
    {
        *ordinal += 1;
        if !literal_source.is_empty() {
            state.run.push(Element::Text(literal_source));
            state.run_has_content = true;
        }
        return;
    }
    let at_start = state.output.is_empty() && state.run.is_empty();
    let scored = attributes.remove(WIKIDOT_SCORE_ANCHOR_ATTRIBUTE).is_some();
    let keep_preceding_break = attributes
        .remove(WIKIDOT_SCORE_KEEP_PRECEDING_BREAK_ATTRIBUTE)
        .is_some();
    let keep_closing_break = attributes
        .remove(WIKIDOT_SCORE_KEEP_CLOSING_BREAK_ATTRIBUTE)
        .is_some();
    let keep_trailing_break = attributes
        .remove(WIKIDOT_SCORE_KEEP_TRAILING_BREAK_ATTRIBUTE)
        .is_some();
    let scored_after_list = attributes
        .remove(WIKIDOT_SCORE_ANCHOR_AFTER_LIST_ATTRIBUTE)
        .is_some();
    let scored_after_anchor_break = attributes
        .remove(WIKIDOT_SCORE_ANCHOR_AFTER_ANCHOR_BREAK_ATTRIBUTE)
        .is_some();
    let _ = attributes
        .remove(WIKIDOT_SCORE_ANCHOR_AFTER_ANCHOR_BLANK_ATTRIBUTE)
        .is_some();
    let _ = attributes
        .remove(WIKIDOT_SCORE_ANCHOR_UNWRAPPED_ATTRIBUTE)
        .is_some();
    let _ = attributes.remove(WIKIDOT_SCORE_BARE_AFTER_BLOCK_ATTRIBUTE);
    let follows_anchor_break =
        matches!(state.output.last(), Some(Element::Anchor { .. }))
            && !state.run.is_empty()
            && state
                .run
                .iter()
                .all(|item| matches!(item, Element::LineBreak | Element::LineBreaks(_)));
    if scored && !follows_anchor_break {
        let mut popped = false;
        while matches!(
            state.run.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) {
            state.run.pop();
            popped = true;
        }
        if keep_preceding_break && popped {
            state.run.push(Element::LineBreak);
        }
    }
    let current = *ordinal;
    *ordinal += 1;
    if valid.contains(&current) {
        if scored
            && scored_after_anchor_break
            && !state.effects.scored_span_closed
            && matches!(state.output.last(), Some(Element::Anchor { .. }))
            && !state.run.is_empty()
            && state
                .run
                .iter()
                .all(|item| matches!(item, Element::Text(text) if text.trim().is_empty()))
        {
            state.run.clear();
        }
        let closed_scored_anchor = active
            .anchor_position()
            .is_some_and(|position| active.scope_is_scored(position));
        if !wikidot_close_anchor_scope(
            &mut state.output,
            &mut state.run,
            active,
            &mut state.last_run_outer_scope,
            true,
        ) {
            flush_run(
                &mut state.output,
                &mut state.run,
                active,
                &mut state.last_run_outer_scope,
            );
            if scored && active.istack_unlinked_unscored_anchor_closers > 0 {
                active.nested_scored_inner_anchor_closers +=
                    active.istack_unlinked_unscored_anchor_closers;
                active.istack_unlinked_unscored_anchor_closers = 0;
            } else if !scored {
                active.istack_unlinked_unscored_anchor_closers = 0;
            }
        } else {
            if closed_scored_anchor {
                active.nested_scored_anchor_closers += 1;
            }
            if scored {
                active.nested_scored_inner_anchor_closers +=
                    1 + active.nested_unscored_anchor_closers;
                active.nested_unscored_anchor_closers = 0;
            } else {
                active.nested_unscored_anchor_closers += 1;
                active.nested_scored_inner_anchor_closers = 0;
            }
        }
        if scored
            && scored_after_anchor_break
            && !state.effects.scored_span_closed
            && matches!(state.output.last(), Some(Element::Anchor { .. }))
        {
            state.output.push(Element::LineBreak);
        }
        let leading_space =
            matches!(source.peek(), Some(Element::Text(text)) if text == " ");
        if leading_space {
            source.next();
            let at_start = state.output.is_empty() && state.run.is_empty();
            let empty_scored_anchor_body = scored
                && matches!(
                    source.peek(),
                    Some(Element::Partial(PartialElement::InlineAnchorClose(_)))
                );
            if !empty_scored_anchor_body
                && span_leading_space_hoists(at_start, active, &state.output)
            {
                state.run.push(text!(" "));
                flush_run(
                    &mut state.output,
                    &mut state.run,
                    active,
                    &mut state.last_run_outer_scope,
                );
            }
        }
        active.push(
            ScopeKind::Anchor,
            ScopeWrapper::Anchor { attributes, target },
            scored,
        );
        let Some(scope) = active.scopes.last_mut() else {
            unreachable!();
        };
        scope.keep_closing_break = keep_closing_break;
        scope.keep_trailing_break = keep_trailing_break;
        if scored {
            if scored_after_list {
                active.scored_anchor_after_list_position = active.anchor_position();
            }
            state.effects.scored_span_opened_at_start |=
                at_start && !state.opened_unscored_in_sequence;
            state.effects.scored_anchor_opened_at_start |=
                at_start && !state.opened_unscored_in_sequence;
            *trim_next_break = true;
        } else {
            state.opened_unscored_in_sequence = true;
        }
    } else {
        flush_run(
            &mut state.output,
            &mut state.run,
            active,
            &mut state.last_run_outer_scope,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn lower_inline_anchor_close<'t, I>(
    state: &mut SequenceLoweringState<'t>,
    source: &mut std::iter::Peekable<I>,
    valid: &BTreeSet<usize>,
    ordinal: &mut usize,
    active: &mut ActiveScopes<'t>,
    trim_next_break: &mut bool,
    after_collapsible: bool,
    after_table: bool,
    after_closed_block: bool,
    close_source: Cow<'t, str>,
) where
    I: Iterator<Item = Element<'t>>,
{
    let resolved = active.peek_close(InlineTag::Anchor);
    if valid.contains(&*ordinal)
        && matches!(
            active.wrap_suppression,
            ScopeWrapSuppression::BeforeOrdinal(watermark)
                if resolved.is_some_and(|position| position < watermark)
        )
    {
        *ordinal += 1;
        return;
    }
    if valid.contains(&*ordinal)
        && !pending_block_closer_literal(&state.output, &state.run)
    {
        let crosses_list = match resolved {
            Some(position) => {
                active.scopes[position].origin < active.list_crossing.last_list_ordinal
            }
            None => true,
        };
        if crosses_list {
            active.list_crossing.post_list_crossed_close = true;
        }
    }
    let scored = resolved.is_some_and(|position| active.scope_is_scored(position));
    let keep_closing_break =
        resolved.is_some_and(|position| active.scopes[position].keep_closing_break);
    let keep_trailing_break =
        resolved.is_some_and(|position| active.scopes[position].keep_trailing_break);
    let outer_scored_inner_close = resolved.is_none()
        && valid.contains(ordinal)
        && active.nested_scored_inner_anchor_closers > 0;
    let outer_scored_anchor_close = resolved.is_none()
        && valid.contains(ordinal)
        && (active.nested_scored_anchor_closers > 0
            || active.nested_scored_inner_anchor_closers > 0);
    let closed_at_start = state.output.is_empty() && state.run.is_empty();
    let empty = !resolved.is_some_and(|position| active.scope_has_content(position))
        && state.run.iter().all(
            |element| matches!(element, Element::Text(text) if text.trim().is_empty()),
        );
    let trailing_space =
        !scored && matches!(state.run.last(), Some(Element::Text(text)) if text == " ");
    let trailing_break = !scored
        && !outer_scored_anchor_close
        && matches!(state.run.last(), Some(Element::LineBreak));
    let next_starts_with_space = matches!(
        source.peek(),
        Some(Element::Text(text)) if text.starts_with(' ')
    );
    if trailing_space && resolved.is_none() && valid.contains(ordinal) {
        state.run.pop();
    }
    if (scored && !keep_closing_break) || outer_scored_anchor_close {
        let mut popped_break = false;
        while matches!(
            state.run.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) {
            state.run.pop();
            popped_break = true;
        }
        if popped_break && outer_scored_inner_close {
            while let Some(Element::Text(text)) = state.run.last_mut() {
                let trimmed = text.trim_end_matches([' ', '\t']);
                if trimmed.is_empty() {
                    state.run.pop();
                } else {
                    if trimmed.len() != text.len() {
                        let new_len = trimmed.len();
                        text.to_mut().truncate(new_len);
                    }
                    break;
                }
            }
        }
    } else if trailing_space && next_starts_with_space {
        state.run.pop();
    }
    flush_close_run(
        &mut state.output,
        &mut state.run,
        active,
        &mut state.last_run_outer_scope,
        &mut state.run_has_content,
    );
    let preserve_empty_owner_space = empty
        && !scored
        && matches!(source.peek(), Some(Element::Footnote(_)))
        && sequence_starts_with_repeated_list_marker(&state.output, &state.run)
        && sequence_ends_with_space(&state.output, &state.run);
    let hoisted_trailing_space =
        matches!(state.output.last(), Some(Element::Text(text)) if text == " ");
    let scope_materialized =
        resolved.is_some_and(|position| active.scope_has_content(position));
    let current = *ordinal;
    *ordinal += 1;
    if valid.contains(&current) {
        if !(preserve_empty_owner_space || empty && scored) && scope_materialized {
            trim_trailing_space(&mut state.output);
        }
        if let Some(position) = resolved {
            let crossed_collapsible_empty_close = active.scope_is_pending(position)
                && (after_collapsible
                    || matches!(state.output.last(), Some(Element::Collapsible { .. })));
            let crossed_table_scored_empty_close =
                scored && active.scope_is_pending(position) && after_table;
            let crossed_block_scored_empty_close = scored
                && active.scope_is_pending(position)
                && active.scope_has_content(position)
                && after_closed_block;
            if !crossed_collapsible_empty_close
                && !crossed_table_scored_empty_close
                && !crossed_block_scored_empty_close
                && (!active.scope_has_content(position)
                    || !active.scope_materialized(position))
            {
                state
                    .run
                    .push(Element::Partial(PartialElement::WikidotEmptyInlineOwner));
                flush_run(
                    &mut state.output,
                    &mut state.run,
                    active,
                    &mut state.last_run_outer_scope,
                );
            }
            if active.scored_anchor_after_list_position == Some(position) {
                active.scored_anchor_after_list_position = None;
            }
            active.commit_close_no_reopen(position);
            active.pop_istack_through_anchor();
            if crossed_table_scored_empty_close {
                if active.nested_scored_anchor_closers > 0 {
                    active.nested_scored_anchor_crossed_block = true;
                }
                if state.output.is_empty()
                    && state.run.is_empty()
                    && let Some(Element::Text(text)) = source.peek_mut()
                {
                    let trimmed = text.trim_start_matches([' ', '\t']);
                    if trimmed.is_empty() {
                        source.next();
                    } else if trimmed.len() != text.len() {
                        *text = Cow::Owned(trimmed.to_owned());
                    }
                }
            }
        }
        if (trailing_space || hoisted_trailing_space || trailing_break)
            && !next_starts_with_space
            && !matches!(
                source.peek(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            )
            && !empty
            && !scored
            && !outer_scored_inner_close
            && (!trailing_break || !state.saw_block || state.saw_table_block)
        {
            if source.peek().is_some() {
                state.output.push(text!(" "));
            } else if !trailing_break && active.hoist_trailing_space_at_end {
                active.hoisted_trailing_space_out = true;
            }
        }
        let mut outer_scored_block_close = false;
        if resolved.is_none() && active.killed_scored_anchor_closers > 0 {
            active.killed_scored_anchor_closers -= 1;
            outer_scored_block_close = true;
        }
        if resolved.is_none() && active.nested_scored_anchor_closers > 0 {
            active.nested_scored_anchor_closers -= 1;
            if active.nested_scored_anchor_crossed_block {
                outer_scored_block_close = true;
                if active.nested_scored_anchor_closers == 0 {
                    active.nested_scored_anchor_crossed_block = false;
                }
            }
        }
        if resolved.is_none() && active.nested_scored_inner_anchor_closers > 0 {
            active.nested_scored_inner_anchor_closers -= 1;
            if !outer_scored_block_close {
                state.effects.scored_inner_anchor_closed = true;
                state.effects.scored_inner_anchor_content_after = false;
                state.effects.scored_span_closed_at_start |= closed_at_start;
                *trim_next_break = true;
            }
        } else if resolved.is_none() && active.istack_unlinked_unscored_anchor_closers > 0
        {
            active.istack_unlinked_unscored_anchor_closers -= 1;
        } else if resolved.is_none() && active.nested_unscored_anchor_closers > 0 {
            active.nested_unscored_anchor_closers -= 1;
        }
        if scored || outer_scored_block_close {
            state.effects.scored_span_closed = true;
            state.effects.scored_span_closed_anywhere = true;
            state.effects.scored_span_closed_at_start |= closed_at_start;
            state.effects.scored_span_content_after = false;
            if !keep_trailing_break {
                *trim_next_break = true;
            }
        }
        state.preserve_space_before_footnote |= preserve_empty_owner_space;
    } else {
        if !close_source.trim().is_empty() {
            state.run_has_content = true;
        }
        state.run.push(Element::Text(close_source));
    }
}

#[allow(clippy::too_many_arguments)]
fn lower_self_contained_inline_scope_element<'t, I>(
    state: &mut SequenceLoweringState<'t>,
    source: &mut std::iter::Peekable<I>,
    mut element: Element<'t>,
    valid: &BTreeSet<usize>,
    ordinal: &mut usize,
    active: &mut ActiveScopes<'t>,
    trim_next_break: &mut bool,
    bib: &mut Option<BibliographyLowering<'_, 't>>,
    is_stopped_pre: bool,
    stopped_carries_anchor_close: bool,
) where
    I: Iterator<Item = Element<'t>>,
{
    let mut nested_active = ActiveScopes::default();
    let root_parts = inline_scope_parts(&element);
    if let Some((tag, wrapper)) = &root_parts {
        nested_active.istack.clone_from(&active.istack);
        nested_active.istack_push_inline(*tag, wrapper.clone());
        let outer_next_is_break = matches!(
            source.peek(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        );
        let outer_next_starts_with_space = matches!(
            source.peek(),
            Some(Element::Text(text)) if text.starts_with(' ')
        );
        nested_active.hoist_trailing_space_at_end = (source.peek().is_some()
            && !outer_next_is_break
            && !outer_next_starts_with_space)
            || (source.peek().is_none() && active.hoist_trailing_space_at_end);
    }
    let lowered = lower_children(
        &mut element,
        valid,
        ordinal,
        &mut nested_active,
        trim_next_break,
        false,
        bib,
    );
    if lowered {
        if is_stopped_pre {
            clear_stop_marker(&mut element);
        } else if let Some((tag, wrapper)) = &root_parts {
            let stolen = nested_active.has_active_scope();
            if stolen {
                nested_active.tidy_close(*tag);
            }
            nested_active.istack.pop();
            active.istack = std::mem::take(&mut nested_active.istack);
            if stolen {
                flush_run(
                    &mut state.output,
                    &mut state.run,
                    active,
                    &mut state.last_run_outer_scope,
                );
                active.push_with_origin(
                    scope_kind_of_wrapper(wrapper),
                    wrapper.clone(),
                    false,
                    *ordinal,
                );
                let children = match &mut element {
                    Element::Container(data) => std::mem::take(data.elements_mut()),
                    Element::Color(color) => {
                        let ColorElement { elements, .. } = color.as_mut();
                        std::mem::take(elements)
                    }
                    _ => unreachable!("lowered inline scope is container or color"),
                };
                state.run.extend(children);
                state.run_has_content = true;
                flush_run(
                    &mut state.output,
                    &mut state.run,
                    active,
                    &mut state.last_run_outer_scope,
                );
                let leftovers: Vec<(ScopeKind, ScopeWrapper<'t>, bool, usize)> =
                    nested_active
                        .iter_active_rev()
                        .map(|scope| {
                            (
                                scope.kind,
                                scope.wrapper.clone(),
                                scope.scored,
                                scope.origin,
                            )
                        })
                        .collect();
                for (kind, leftover_wrapper, scored, origin) in
                    leftovers.into_iter().rev()
                {
                    active.push_with_origin(kind, leftover_wrapper, scored, origin);
                }
                return;
            }
        }
        if nested_active.preserved_trailing_space_in_inline {
            mark_preserve_trailing_space(&mut element);
        }
        state.run.push(element);
        state.run_has_content = true;
        if nested_active.hoisted_trailing_space_out {
            if source.peek().is_some() {
                state.run.push(text!(" "));
                state.preserve_space_before_footnote |=
                    matches!(source.peek(), Some(Element::Footnote(_)));
            } else {
                active.hoisted_trailing_space_out |= active.hoist_trailing_space_at_end;
            }
        }
        state.stopped_anchor_commit = stopped_carries_anchor_close;
    } else {
        flush_run(
            &mut state.output,
            &mut state.run,
            active,
            &mut state.last_run_outer_scope,
        );
        state.output.push(element);
        state.last_run_outer_scope.reset();
    }
}

#[allow(clippy::too_many_arguments)]
fn lower_list_child_in_sequence<'t>(
    state: &mut SequenceLoweringState<'t>,
    element: &mut Element<'t>,
    valid: &BTreeSet<usize>,
    ordinal: &mut usize,
    active: &mut ActiveScopes<'t>,
    trim_next_break: &mut bool,
    segment: bool,
    bib: &mut Option<BibliographyLowering<'_, 't>>,
    blank_anchor_reopen: bool,
    stopped_pair_ends_at_list: bool,
) {
    let native_list_takes_run_breaks = matches!(
        element,
        Element::List {
            wikidot_explicit_block: false,
            ..
        }
    ) && active.has_span_or_size_scope()
        && !matches!(
            state.run.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        )
        && state.run.iter().any(|run_element| match run_element {
            Element::LineBreak | Element::LineBreaks(_) => false,
            Element::Text(text) => !text.trim().is_empty(),
            _ => true,
        });
    if native_list_takes_run_breaks {
        state.run.push(Element::LineBreak);
        state.run.push(Element::LineBreak);
    }
    // cc/li/size/ul, cc/li/span/ul: a span/size scope opened in an
    // explicit item body with no inline content before the native list
    // still leaves its two-break segment in live, where the run is empty
    // because the opener's newline was trimmed. The segment is kept only
    // when the item sequence so far is empty, ends in text plus a break,
    // or ends in an explicit list; after a heading, rule, quote, frame,
    // image, or a native list, live keeps no remnant.
    let explicit_item_scope_remnant = matches!(
        element,
        Element::List {
            wikidot_explicit_block: false,
            ..
        }
    ) && active.explicit_item_depth > 0
        && active.has_span_or_size_scope()
        && active.active_scopes_all_span_size()
        && active
            .active_tail
            .is_some_and(|tail| !active.explicit_item_entry_scopes.contains(&tail))
        && state.run.is_empty()
        && matches!(
            state.output.as_slice(),
            [] | [.., Element::Text(_), Element::LineBreak]
                | [
                    ..,
                    Element::List {
                        wikidot_explicit_block: true,
                        ..
                    },
                ]
        );
    if explicit_item_scope_remnant {
        state.run.push(Element::LineBreak);
        state.run.push(Element::LineBreak);
    }
    flush_run(
        &mut state.output,
        &mut state.run,
        active,
        &mut state.last_run_outer_scope,
    );
    if matches!(
        element,
        Element::List {
            wikidot_explicit_block: true,
            ..
        }
    ) {
        end_anchor_at_explicit_list(
            &mut state.output,
            &mut state.run,
            active,
            &mut state.last_run_outer_scope,
            blank_anchor_reopen,
        );
    }
    let synthetic_non_empty_before: Vec<bool> = match element {
        Element::List {
            items,
            wikidot_unclosed: false,
            ..
        } => items
            .iter()
            .map(|item| match item {
                ListItem::Elements {
                    elements,
                    attributes,
                } => {
                    !elements.is_empty()
                        && attributes.get().get("style").is_some_and(|s| {
                            s == "list-style: none"
                                || s == "list-style: none; display: inline"
                        })
                }
                _ => false,
            })
            .collect(),
        _ => Vec::new(),
    };
    lower_children(
        element,
        valid,
        ordinal,
        active,
        trim_next_break,
        segment,
        bib,
    );
    if !synthetic_non_empty_before.is_empty()
        && let Element::List { items, .. } = element
        && items.len() == synthetic_non_empty_before.len()
    {
        let mut idx = 0usize;
        items.retain(|item| {
            let was_non_empty = synthetic_non_empty_before[idx];
            idx += 1;
            !(was_non_empty
                && matches!(
                    item,
                    ListItem::Elements { elements, .. } if elements.is_empty()
                ))
        });
    }
    if stopped_pair_ends_at_list {
        active.retire_span_scopes();
        active.retire_size_scopes();
        active.drop_anchor_scopes();
    }
}

/// Whether the tabview's last tab ends with a heading or math block: the
/// tail break live keeps is only eaten in that shape; a tab ending in a
/// paragraph already emits its bare tail break.
fn tabview_ends_with_heading_or_math(element: &Element<'_>) -> bool {
    let Element::TabView(items) = element else {
        return false;
    };
    let Some(last) = items.last() else {
        return false;
    };
    fn ends_with_heading_or_math(elements: &[Element<'_>]) -> bool {
        match elements.last() {
            Some(Element::Math { .. }) => true,
            Some(Element::Container(container)) => {
                matches!(container.ctype(), ContainerType::Header(_))
                    || ends_with_heading_or_math(container.elements())
            }
            Some(Element::LineBreak | Element::LineBreaks(_)) => elements
                .split_last()
                .is_some_and(|(_, rest)| ends_with_heading_or_math(rest)),
            _ => false,
        }
    }
    ends_with_heading_or_math(last.elements())
}

#[allow(clippy::too_many_arguments)]
fn lower_block_or_container_in_sequence<'t, I>(
    state: &mut SequenceLoweringState<'t>,
    source: &mut std::iter::Peekable<I>,
    mut element: Element<'t>,
    valid: &BTreeSet<usize>,
    ordinal: &mut usize,
    active: &mut ActiveScopes<'t>,
    trim_next_break: &mut bool,
    bib: &mut Option<BibliographyLowering<'_, 't>>,
    root_structural_boundary: bool,
    segment: bool,
    bare_root: bool,
) where
    I: Iterator<Item = Element<'t>>,
{
    let mut tabview_scope_died = false;
    let tabview_entry_scopes = if matches!(element, Element::TabView(_)) {
        active.label_scope_count()
    } else {
        0
    };
    if matches!(element, Element::Table(_)) {
        state.saw_table_block = true;
    }
    state.saw_block = true;
    let list_scope_wrappers = if root_structural_boundary
        && active.has_active_scope()
        && matches!(
            &element,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        ) {
        let wrappers = active.scope_wrappers();
        if wrappers.is_empty() {
            None
        } else {
            Some(wrappers)
        }
    } else {
        None
    };
    let list_legacy = matches!(element, Element::List { .. });
    let mut blank_anchor_reopen = false;
    let mut vanished_empty_explicit_list = false;
    let stopped_pair_ends_at_list = if let Element::List { attributes, .. } = &mut element
    {
        blank_anchor_reopen = attributes
            .remove(WIKIDOT_QUOTE_BLANK_ANCHOR_MARKER)
            .is_some();
        vanished_empty_explicit_list = attributes
            .remove(WIKIDOT_QUOTE_EMPTY_EXPLICIT_LIST_MARKER)
            .is_some();
        let stopped = attributes
            .remove(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER)
            .is_some();
        if stopped {
            strip_span_list_close_tail_markers(attributes);
            strip_understrike_list_close_tail_markers(attributes);
            strip_format_label_list_close_tail_markers(attributes);
        }
        stopped
    } else {
        false
    };
    let mut child_hoisted_trailing_space = false;
    if list_legacy {
        lower_list_child_in_sequence(
            state,
            &mut element,
            valid,
            ordinal,
            active,
            trim_next_break,
            segment,
            bib,
            blank_anchor_reopen,
            stopped_pair_ends_at_list,
        );
    } else {
        if active.in_blockquote_children
            && let Element::Container(mut container) = element
        {
            let unwrap_scored_anchor_open = container.ctype() == ContainerType::Paragraph
                && source.peek().is_none()
                && matches!(
                    container.elements().last(),
                    Some(Element::Partial(PartialElement::InlineAnchorOpen(attrs, _)))
                        if attrs.get().contains_key(WIKIDOT_SCORE_ANCHOR_ATTRIBUTE)
                );
            let unwrap_scored_close = unwrap_scored_anchor_open
                || (container.ctype() == ContainerType::Paragraph
                    && match paragraph_ends_with_unmatched_close(container.elements()) {
                        Some(ScopeKind::Anchor) => {
                            active
                                .anchor_position()
                                .is_some_and(|p| active.scope_is_scored(p))
                                || active.nested_scored_anchor_closers > 0
                                || active.killed_scored_anchor_closers > 0
                        }
                        Some(ScopeKind::Span) => active
                            .iter_active_rev()
                            .any(|s| s.kind == ScopeKind::Span && s.scored),
                        _ => false,
                    });
            if unwrap_scored_close {
                flush_run(
                    &mut state.output,
                    &mut state.run,
                    active,
                    &mut state.last_run_outer_scope,
                );
                let prev_bq = active.in_blockquote_children;
                active.in_blockquote_children = false;
                lower_sequence(
                    container.elements_mut(),
                    valid,
                    ordinal,
                    active,
                    trim_next_break,
                    bib,
                    LowerSeqFlags {
                        root_structural_boundary: false,
                        segment,
                        bare_root: false,
                        after_collapsible: false,
                        after_table: false,
                        after_closed_block: false,
                    },
                );
                active.in_blockquote_children = prev_bq;
                state.output.append(container.elements_mut());
                return;
            }
            element = Element::Container(container);
        }
        if !active.reopens_span() {
            strip_redundant_align_head_breaks(&mut element, active);
        }
        let block_boundary = is_block_boundary(&element);
        let last_is_pb = matches!(
            state.output.last(),
            Some(Element::Container(c)) if c.ctype() == ContainerType::Paragraph
        ) || state.output.last().is_some_and(is_block_boundary);
        let next_is_block_boundary_not_align = matches!(
            source.peek(),
            Some(next) if is_block_boundary(next)
                && !matches!(next, Element::Container(c) if matches!(c.ctype(), ContainerType::Align(_)))
        );
        if block_boundary
            && !matches!(&element, Element::Container(c) if matches!(c.ctype(), ContainerType::Align(_)))
            && !state.run.is_empty()
            && last_is_pb
            && active.has_active_scope()
            && state
                .run
                .iter()
                .all(|e| matches!(e, Element::LineBreak | Element::LineBreaks(_)))
        {
            state.run.clear();
        }
        if is_break_only_span(&element)
            && last_is_pb
            && next_is_block_boundary_not_align
            && active.has_active_scope()
        {
            return;
        }
        if block_boundary && active.has_active_scope() {
            strip_trailing_space_from_vec(&mut state.run);
        }
        if is_wikidot_heading(&element) {
            emit_heading_inline_closure(
                &mut state.output,
                &mut state.run,
                active,
                &mut state.last_run_outer_scope,
            );
        }
        flush_run(
            &mut state.output,
            &mut state.run,
            active,
            &mut state.last_run_outer_scope,
        );
        if matches!(element, Element::TabView(_)) {
            emit_tabview_lead_segment(&mut state.output, active);
        }
        if !bare_root
            && matches!(
                &element,
                Element::Container(c) if matches!(c.ctype(), ContainerType::Align(_))
            )
            && state.output.last().is_some_and(is_break_only_span)
            && let Some(id_spans) = active_id_span_wrappers(active)
        {
            state
                .output
                .push(Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    wrap_scope_elements(&id_spans, Vec::new()),
                    AttributeMap::new(),
                ))));
        }
        let is_paragraph = matches!(
            &element,
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
        );
        let quoted_table_span_close_tail = active.in_blockquote_children
            && matches!(state.output.last(), Some(Element::Table(table)) if table.table_type == TableType::Simple)
            && matches!(
                &element,
                Element::Container(container) if is_paragraph
                    && matches!(
                        container.elements(),
                        [
                            Element::Partial(PartialElement::InlineSpanClose(_)),
                            Element::LineBreak | Element::LineBreaks(_),
                            Element::Partial(PartialElement::InlineSpanClose(_)),
                        ]
                    )
            );
        let mut skip_lower_children = false;
        if block_boundary {
            if !segment {
                active.drop_anchor_scopes();
                if active.cell_local
                    && matches!(
                        &element,
                        Element::Container(c)
                            if matches!(
                                c.ctype(),
                                ContainerType::Align(_) | ContainerType::Div
                            )
                    )
                {
                    active.sync_chain_to_istack();
                }
            } else if !matches!(element, Element::Table(_)) {
                if align_head_joins_previous_chunk(&state.output, &element, active)
                    && let Some(position) = active.anchor_position()
                {
                    active.kill_from(position);
                }
                close_live_anchor(
                    &mut state.output,
                    &mut state.run,
                    active,
                    &mut state.last_run_outer_scope,
                );
                active.enter_block();
                if matches!(
                    &element,
                    Element::Container(c)
                        if matches!(
                            c.ctype(),
                            ContainerType::Align(_) | ContainerType::Div
                        )
                ) {
                    active.sync_chain_to_istack();
                }
                if let Element::Collapsible(collapsible) = &mut element
                    && active.has_anchor_scope()
                {
                    collapsible.wikidot_block_open_elements =
                        active.nested_empty_copies();
                    let Some(position) = active.anchor_position() else {
                        unreachable!();
                    };
                    active.kill_from(position);
                }
                if let Element::Code(code_block) = &mut element
                    && active.has_anchor_scope()
                {
                    code_block.wikidot_block_open_elements = active.nested_empty_copies();
                    let Some(position) = active.anchor_position() else {
                        unreachable!();
                    };
                    active.kill_from(position);
                }
                if let Element::Math(math) = &mut element
                    && active.has_anchor_scope()
                {
                    math.wikidot_block_open_elements = active.nested_empty_copies();
                    let Some(position) = active.anchor_position() else {
                        unreachable!();
                    };
                    active.kill_from(position);
                }
                if is_wikidot_embed_no_match_error_block(&element)
                    && let Some(position) = active.anchor_position()
                {
                    active.kill_from(position);
                }
                if rewrite_unknown_module_under_anchor(
                    &mut element,
                    active,
                    trim_next_break,
                ) {
                    skip_lower_children = true;
                } else if matches!(element, Element::Module(_) | Element::Style(_)) {
                    *trim_next_break = true;
                    if active.has_anchor_scope()
                        && let Some(position) = active.anchor_position()
                    {
                        active.kill_from(position);
                    }
                }
            } else if let Element::Table(table) = &element
                && active.enclosing_block_depth > 0
                && let Some(position) = active.anchor_position()
                && !active.scope_is_scored(position)
            {
                let has_scored_anchor = table.rows.iter().any(|row| {
                    row.cells.iter().any(|cell| {
                        cell.elements.iter().any(|el| {
                            matches!(
                                el,
                                Element::Partial(PartialElement::InlineAnchorOpen(attrs, _))
                                    if attrs.get().contains_key(WIKIDOT_SCORE_ANCHOR_ATTRIBUTE)
                            )
                        })
                    })
                });
                state.output.extend(active.nested_empty_copies());
                active.pop_istack_through_anchor();
                active.kill_from(position);
                if has_scored_anchor {
                    active.nested_scored_inner_anchor_closers += 1;
                }
            }
        } else if is_paragraph && segment {
            if !matches!(state.output.last(), Some(Element::Table(_))) {
                active.sync_chain_to_istack();
            }
            if active.in_blockquote_children
                && matches!(
                    state.output.last(),
                    Some(Element::Container(prev_bq))
                        if prev_bq.ctype() == ContainerType::Blockquote
                            && matches!(
                                prev_bq.elements().last(),
                                Some(Element::Anchor { elements, .. })
                                    if !elements.is_empty()
                            )
                )
                && let Some(position) = active.anchor_position()
                && active.scope_is_scored(position)
                && active.scope_is_pending(position)
            {
                state.output.append(&mut active.copies_from(position));
                active.kill_from(position);
                active.killed_scored_anchor_closers += 1;
            }
            close_live_anchor(
                &mut state.output,
                &mut state.run,
                active,
                &mut state.last_run_outer_scope,
            );
            if active.heading.wrapper_dying {
                active.heading.wrapper_dying = false;
                if let Some(wrapper) = active.heading.wrapper.take() {
                    active.kill_scope(wrapper);
                }
            }
            active.pend_all();
        } else if is_paragraph
            && active.cell_local
            && !matches!(state.output.last(), Some(Element::Table(_)))
        {
            active.sync_chain_to_istack();
        }
        if let Element::WikidotBlockFrame(frame) = &mut element
            && let Some(link) = &mut frame.collapsible_link
        {
            link.spans = if link.heading.is_some() {
                active
                    .wikidot_size_label_spans()
                    .into_iter()
                    .take(1)
                    .collect()
            } else {
                active.wikidot_collapsible_label_spans()
            };
        }
        attach_wikidot_block_label_spans(&mut element, active, trim_next_break);
        let watermark = if block_boundary {
            Some(active.begin_watch())
        } else {
            None
        };
        if is_wikidot_reopen_collapsible_frame(&element) {
            let mut anchor_positions = Vec::new();
            for position in active.active_positions() {
                if active.scopes[position].kind == ScopeKind::Anchor {
                    anchor_positions.push(position);
                }
            }
            for position in anchor_positions {
                active.kill_scope(position);
            }
        }
        let root_parts = inline_scope_parts(&element);
        let mut pushed_inline = false;
        if let Some((tag, wrapper)) = &root_parts {
            pushed_inline = !active.istack.iter().any(|entry| entry.tag() == *tag);
            active.istack_push_inline(*tag, wrapper.clone());
        }
        let prev_hoist_at_end = active.hoist_trailing_space_at_end;
        let prev_hoisted_out = active.hoisted_trailing_space_out;
        let prev_preserved_trailing_space = active.preserved_trailing_space_in_inline;
        if root_parts.is_some() {
            let outer_next_is_break = matches!(
                source.peek(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            );
            let outer_next_starts_with_space = matches!(
                source.peek(),
                Some(Element::Text(text)) if text.starts_with(' ')
            );
            active.hoist_trailing_space_at_end = (source.peek().is_some()
                && !outer_next_is_break
                && !outer_next_starts_with_space)
                || (source.peek().is_none() && prev_hoist_at_end);
        } else {
            active.hoist_trailing_space_at_end = false;
        }
        active.hoisted_trailing_space_out = false;
        active.preserved_trailing_space_in_inline = false;
        let previous_next_reopen = active.heading.next_is_reopen_collapsible;
        active.heading.next_is_reopen_collapsible = previous_next_reopen
            || (is_wikidot_heading(&element)
                && source
                    .peek()
                    .is_some_and(is_wikidot_reopen_collapsible_frame));
        let trim_scoped_to_format_container = matches!(
            &element,
            Element::Container(container) if matches!(
                container.ctype(),
                ContainerType::Bold
                    | ContainerType::Italics
                    | ContainerType::Underline
                    | ContainerType::Strikethrough
                    | ContainerType::Superscript
                    | ContainerType::Subscript
                    | ContainerType::Monospace
            )
        );
        let trim_before_children = *trim_next_break;
        if !skip_lower_children {
            lower_children(
                &mut element,
                valid,
                ordinal,
                active,
                trim_next_break,
                segment,
                bib,
            );
        }
        if trim_scoped_to_format_container {
            *trim_next_break = trim_before_children;
        }
        if quoted_table_span_close_tail
            && let Element::Container(paragraph) = &mut element
        {
            let children = paragraph.elements_mut();
            while let [Element::Container(span)] = children.as_mut_slice()
                && span.ctype() == ContainerType::Span
                && !span.elements().is_empty()
                && span.elements().iter().all(is_break_only_inline_tree)
            {
                *children = mem::take(span.elements_mut());
            }
        }
        child_hoisted_trailing_space =
            root_parts.is_some() && active.hoisted_trailing_space_out;
        if root_parts.is_some() && active.preserved_trailing_space_in_inline {
            mark_preserve_trailing_space(&mut element);
        }
        active.hoist_trailing_space_at_end = prev_hoist_at_end;
        active.hoisted_trailing_space_out = prev_hoisted_out;
        active.preserved_trailing_space_in_inline = prev_preserved_trailing_space;
        if matches!(&element, Element::Container(c) if matches!(c.ctype(), ContainerType::Align(_)))
            && let Some(id_spans) = active_id_span_wrappers(active)
            && let Element::Container(c) = &mut element
            && !c.elements().is_empty()
        {
            c.elements_mut()
                .push(Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    wrap_scope_elements(&id_spans, Vec::new()),
                    AttributeMap::new(),
                ))));
        }
        if matches!(&element, Element::Container(c) if matches!(c.ctype(), ContainerType::Align(_)))
            && active
                .anchor_position()
                .is_some_and(|position| active.scope_is_scored(position))
            && let Element::Container(c) = &mut element
        {
            let elems = c.elements_mut();
            if let Some(Element::Anchor {
                elements: anchor_elems,
                ..
            }) = elems.last_mut()
                && !anchor_elems.is_empty()
            {
                anchor_elems
                    .push(Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap()));
                let len = elems.len();
                if len >= 3
                    && matches!(
                        &elems[len - 3],
                        Element::Container(prev)
                            if matches!(prev.ctype(), ContainerType::Align(_))
                    )
                    && matches!(elems[len - 2], Element::LineBreak)
                {
                    elems[len - 2] =
                        Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap());
                }
            }
        }
        if matches!(&element, Element::Container(c) if c.ctype() == ContainerType::Div)
            && let Some(id_spans) = active_id_span_wrappers(active)
            && let Element::Container(c) = &mut element
            && matches!(
                c.elements().first(),
                Some(Element::Container(first))
                    if first.ctype() == ContainerType::Paragraph
            )
        {
            let mut leading = wrap_scope_elements(&id_spans, Vec::new());
            leading.append(c.elements_mut());
            *c.elements_mut() = leading;
        }
        if let Element::Collapsible(collapsible) = &mut element
            && collapsible.show_bottom
        {
            let after_spans = active.wikidot_collapsible_label_spans();
            if after_spans != collapsible.wikidot_label_spans {
                collapsible.wikidot_bottom_label_spans = Some(after_spans);
            }
        }
        active.heading.next_is_reopen_collapsible = previous_next_reopen;
        if matches!(&element, Element::Container(c) if matches!(c.ctype(), ContainerType::Align(_)))
            && matches!(
                state.output.as_slice(),
                [.., boundary, last]
                    if is_break_only_span(last) && is_block_boundary(boundary)
            )
            && let Element::Container(c) = &mut element
        {
            while matches!(c.elements().first(), Some(e) if is_break_only_span(e)) {
                c.elements_mut().remove(0);
            }
        }
        clear_format_label_inside_marker(&mut element);
        if let Some((tag, _)) = root_parts {
            if stopped_pre_segment(&element) {
                clear_stop_marker(&mut element);
            } else if pushed_inline {
                active.istack_retract_inline(tag);
            }
        }
        if let Some(watermark) = watermark {
            let completed = active.end_watch();
            active.drop_block_boundary_scopes(watermark, &completed);
        }
        if matches!(element, Element::TabView(_))
            && subtree_contains_block_math_or_heading(&element)
        {
            // A heading/math inside the tabview kills crossing span/size
            // scopes during children lowering; live keeps one bare break
            // after the tabview for the eaten close-line break (census
            // cc/size|span/tab/h1), where FTML dropped it entirely.
            // Inside a list item the following segment already emits
            // its breaks, so the bare break is only for segment
            // sequences (root/div), where the segment is dropped.
            tabview_scope_died = segment
                && tabview_entry_scopes > active.label_scope_count()
                && tabview_ends_with_heading_or_math(&element);
        }
        if matches!(element, Element::Math { .. })
            || (matches!(element, Element::TabView(_))
                && subtree_contains_block_math_or_heading(&element))
        {
            active.retire_span_scopes();
        }
    }
    if let Some(scopes) = list_scope_wrappers {
        let active_after = active.label_scope_count();
        if active_after == scopes.len() {
            let wrapped = wrap_scope_elements(&scopes, vec![Element::LineBreak]);
            state
                .output
                .push(Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    wrapped,
                    AttributeMap::new(),
                ))));
            state.last_run_outer_scope.reset();
        } else if active_after == 0 {
            state
                .output
                .extend(wrap_scope_elements(&scopes, vec![Element::LineBreak]));
            state.last_run_outer_scope.reset();
        }
    }
    // A module placeholder inside a span/size scope stays wrapped by the
    // scope in live output (an empty scope around a CSS module, census
    // c/cp/cl size|span/css); without the wrap the emptied scope drops.
    let element = if matches!(element, Element::Module(_) | Element::Style(_)) {
        let wrappers = active.scope_wrappers();
        if wrappers.is_empty() {
            element
        } else {
            wrap_scope_elements(&wrappers, vec![element])
                .into_iter()
                .next()
                .expect("wrap_scope_elements preserves the element")
        }
    } else {
        element
    };
    let is_tabview = matches!(element, Element::TabView(_));
    let is_vanished_empty_list =
        matches!(&element, Element::List { items, .. } if items.is_empty());
    if !vanished_empty_explicit_list
        && !is_empty_paragraph(&element)
        && !is_vanished_empty_div(&element)
        && !is_vanished_empty_list
    {
        state.output.push(element);
        state.last_run_outer_scope.reset();
        if child_hoisted_trailing_space {
            if source.peek().is_some() {
                state.run.push(text!(" "));
                state.run_has_content = true;
                state.preserve_space_before_footnote |=
                    matches!(source.peek(), Some(Element::Footnote(_)));
            } else {
                active.hoisted_trailing_space_out |= active.hoist_trailing_space_at_end;
            }
        }
    } else if vanished_empty_explicit_list || is_vanished_empty_div(&element) {
        state.last_run_outer_scope.reset();
    }
    if is_tabview && tabview_scope_died {
        state.output.push(Element::LineBreak);
        state.last_run_outer_scope.reset();
    }
    if is_tabview {
        emit_tabview_trail_segment(&mut state.output, source.peek(), active);
    }
}

fn lower_sequence<'t>(
    elements: &mut Vec<Element<'t>>,
    valid: &BTreeSet<usize>,
    ordinal: &mut usize,
    active: &mut ActiveScopes<'t>,
    trim_next_break: &mut bool,
    bib: &mut Option<BibliographyLowering<'_, 't>>,
    flags: LowerSeqFlags,
) -> SequenceEffects {
    let LowerSeqFlags {
        root_structural_boundary,
        segment,
        bare_root,
        after_collapsible,
        after_table,
        after_closed_block,
    } = flags;
    split_code_children_of_format_containers(elements);
    strip_space_after_leading_vanished_units(elements);
    strip_space_after_vanished_units_in_anchors(elements);
    let mut state = SequenceLoweringState::new(elements.len(), bare_root);

    let mut source = mem::take(elements).into_iter().peekable();
    while let Some(mut element) = source.next() {
        let html_line_boundary = match &mut element {
            Element::Html { attributes, .. } => attributes
                .remove(WIKIDOT_HTML_LINE_BOUNDARY_MARKER)
                .is_some(),
            _ => false,
        };
        if matches!(element, Element::List { .. }) {
            active.list_crossing.last_list_ordinal = *ordinal;
        }
        if state.effects.scored_span_closed_anywhere
            && !matches!(
                element,
                Element::LineBreak
                    | Element::LineBreaks(_)
                    | Element::Partial(
                        PartialElement::WikidotEmptyInlineOwner
                            | PartialElement::WikidotEmptyRawSpan
                    )
                    | Element::Partial(PartialElement::InlineSpanClose(_))
            )
            && !(matches!(
                element,
                Element::Partial(PartialElement::InlineAnchorClose(_))
            ) && active.nested_scored_inner_anchor_closers > 0
                && valid.contains(ordinal))
        {
            state.effects.scored_span_content_after = true;
        }
        if state.effects.scored_inner_anchor_closed
            && !matches!(
                element,
                Element::LineBreak
                    | Element::LineBreaks(_)
                    | Element::Partial(
                        PartialElement::WikidotEmptyInlineOwner
                            | PartialElement::WikidotEmptyRawSpan
                    )
                    | Element::Partial(PartialElement::InlineSpanClose(_))
            )
        {
            state.effects.scored_inner_anchor_content_after = true;
        }
        if state.effects.plain_span_closed_at_end
            && !matches!(
                element,
                Element::LineBreak
                    | Element::LineBreaks(_)
                    | Element::Partial(
                        PartialElement::WikidotEmptyInlineOwner
                            | PartialElement::WikidotEmptyRawSpan
                    )
            )
        {
            state.effects.plain_span_closed_at_end = false;
        }
        if state.prev_plain_span_close
            && !matches!(
                element,
                Element::LineBreak
                    | Element::LineBreaks(_)
                    | Element::Partial(PartialElement::InlineSpanOpen(..))
            )
        {
            state.prev_plain_span_close = false;
        }
        if mem::take(&mut active.leading_space_moves_out)
            && move_leading_space_out_of_scope(&mut state, active, &mut element)
        {
            continue;
        }
        if *trim_next_break {
            if matches!(element, Element::LineBreak | Element::LineBreaks(_)) {
                continue;
            }
            *trim_next_break = false;
        }
        if matches!(
            &element,
            Element::Delayed(delayed)
                if delayed.is_wikidot_discarded_control_before_footnote()
        ) {
            state.preserve_space_before_footnote =
                matches!(source.peek(), Some(Element::Footnote(_)));
            continue;
        }
        if matches!(
            element,
            Element::Partial(
                PartialElement::WikidotEmptyInlineOwner
                    | PartialElement::WikidotEmptyRawSpan
            )
        ) {
            if matches!(
                element,
                Element::Partial(PartialElement::WikidotEmptyRawSpan)
            ) {
                active.istack_push_inline(
                    InlineTag::Span,
                    ScopeWrapper::Container {
                        ctype: ContainerType::Span,
                        attributes: AttributeMap::new(),
                    },
                );
                active.istack.pop();
            }
            active.note_spaced_alloc_unit();
            state.effects.saw_empty_inline_owner = true;
            state.preserve_space_before_footnote =
                matches!(source.peek(), Some(Element::Footnote(_)))
                    && sequence_starts_with_repeated_list_marker(
                        &state.output,
                        &state.run,
                    )
                    && sequence_ends_with_space(&state.output, &state.run);
            continue;
        }
        if matches!(&element, Element::Text(text) if spaced_alloc_separator(text)) {
            active.note_spaced_alloc_separator();
        }
        if let Element::Partial(PartialElement::InlineSizeOpen(data)) = element {
            let (style, head_source, empty_raw_units) = *data;
            lower_inline_size_open(
                &mut state,
                &mut source,
                valid,
                ordinal,
                active,
                style,
                head_source,
                empty_raw_units.map(|u| u as usize),
            );
            continue;
        }
        if let Element::Partial(PartialElement::InlineSizeClose(close_source)) = element {
            lower_inline_size_close(
                &mut state,
                &mut source,
                valid,
                ordinal,
                active,
                *close_source,
            );
            continue;
        }
        if let Element::Footnote(reference) = &element {
            if matches!(state.run.last(), Some(Element::LineBreak))
                && sequence_starts_with_repeated_list_marker(&state.output, &state.run)
            {
                state.run.pop();
            }
            if state.preserve_space_before_footnote || reference.preserve_preceding_space
            {
                state.preserve_space_before_footnote = false;
            } else {
                trim_one_trailing_text_space(&mut state.run);
            }
        }
        if active.has_active_scope()
            && let Element::Collapsible(collapsible) = &mut element
        {
            collapsible.wikidot_label_spans = active.wikidot_collapsible_label_spans();
        }
        if active.has_active_scope()
            && let Element::FootnoteBlock {
                wikidot_wrappers, ..
            } = &mut element
        {
            **wikidot_wrappers = active.bibliography_wrappers();
        }
        if let Element::Partial(PartialElement::InlineSpanOpen(
            attributes,
            head_source,
            body_separator,
        )) = element
        {
            lower_inline_span_open(
                &mut state,
                &mut source,
                valid,
                ordinal,
                active,
                trim_next_break,
                attributes,
                *head_source,
                body_separator,
            );
            continue;
        }
        if let Element::Partial(PartialElement::InlineSpanClose(close_source)) = element {
            lower_inline_span_close(
                &mut state,
                &mut source,
                valid,
                ordinal,
                active,
                trim_next_break,
                *close_source,
            );
            continue;
        }
        if let Element::Partial(PartialElement::InlineAnchorOpen(attributes, target)) =
            element
        {
            lower_inline_anchor_open(
                &mut state,
                &mut source,
                valid,
                ordinal,
                active,
                trim_next_break,
                attributes,
                target,
            );
            continue;
        }
        if let Element::Partial(PartialElement::InlineAnchorClose(close_source)) = element
        {
            lower_inline_anchor_close(
                &mut state,
                &mut source,
                valid,
                ordinal,
                active,
                trim_next_break,
                after_collapsible,
                after_table,
                after_closed_block,
                *close_source,
            );
            continue;
        }
        if let Element::Partial(PartialElement::InlineFormatOpen(kind)) = element {
            flush_run(
                &mut state.output,
                &mut state.run,
                active,
                &mut state.last_run_outer_scope,
            );
            let current = *ordinal;
            *ordinal += 1;
            if valid.contains(&current) {
                active.push(
                    ScopeKind::Format(kind),
                    ScopeWrapper::Container {
                        ctype: kind.container_type(),
                        attributes: AttributeMap::new(),
                    },
                    false,
                );
                active.record_open_instance(current);
            } else {
                state
                    .run
                    .push(Element::Text(Cow::Borrowed(kind.open_marker())));
                state.run_has_content = true;
            }
            continue;
        }
        if let Element::Partial(PartialElement::InlineFormatClose(kind)) = element {
            let current = *ordinal;
            *ordinal += 1;
            if valid.contains(&current) {
                let had_trailing_break =
                    matches!(state.run.last(), Some(Element::LineBreak));
                close_flattened_scope(
                    &mut state.output,
                    &mut state.run,
                    active,
                    &mut state.last_run_outer_scope,
                    &mut state.run_has_content,
                    FlattenedScopeClose {
                        tag: inline_tag_for_ctype(kind.container_type()),
                        close_kind: ScopeKind::Format(kind),
                        close_ordinal: current,
                        next: source.peek(),
                    },
                );
                if had_trailing_break
                    && matches!(state.run.last(), Some(Element::LineBreak))
                    && matches!(source.peek(), Some(Element::Text(text)) if text.starts_with(' '))
                    && let Some(Element::Text(text)) = source.next()
                {
                    let trimmed = text.trim_start_matches(' ');
                    if !trimmed.is_empty() {
                        state
                            .run
                            .push(Element::Text(Cow::Owned(trimmed.to_owned())));
                        state.run_has_content = true;
                    }
                }
            } else {
                state
                    .run
                    .push(Element::Text(Cow::Borrowed(kind.close_marker())));
                state.run_has_content = true;
            }
            continue;
        }
        if let Element::Partial(PartialElement::InlineColorOpen(color, background)) =
            element
        {
            flush_run(
                &mut state.output,
                &mut state.run,
                active,
                &mut state.last_run_outer_scope,
            );
            let current = *ordinal;
            *ordinal += 1;
            if valid.contains(&current) {
                active.push(
                    ScopeKind::Color,
                    ScopeWrapper::Color {
                        color: *color,
                        background,
                    },
                    false,
                );
                active.record_open_instance(current);
            }
            continue;
        }
        if let Element::Partial(PartialElement::InlineColorClose) = element {
            let current = *ordinal;
            *ordinal += 1;
            if valid.contains(&current) {
                close_flattened_scope(
                    &mut state.output,
                    &mut state.run,
                    active,
                    &mut state.last_run_outer_scope,
                    &mut state.run_has_content,
                    FlattenedScopeClose {
                        tag: InlineTag::Span,
                        close_kind: ScopeKind::Color,
                        close_ordinal: current,
                        next: source.peek(),
                    },
                );
            } else {
                state.run.push(text!("##"));
                state.run_has_content = true;
            }
            continue;
        }
        if let Element::BibliographyBlock { index, .. } = &element
            && let Some(context) = bib.as_mut()
            && !context.lowered.get(*index).copied().unwrap_or(true)
        {
            flush_run(
                &mut state.output,
                &mut state.run,
                active,
                &mut state.last_run_outer_scope,
            );
            if active.has_anchor_scope() {
                close_live_anchor(
                    &mut state.output,
                    &mut state.run,
                    active,
                    &mut state.last_run_outer_scope,
                );
                let ghosts = active.nested_empty_copies();
                let Some(bibliography) =
                    context.bibliographies.slice_mut().get_mut(*index)
                else {
                    unreachable!("bibliography index checked against lowered bitmap");
                };
                bibliography.set_wikidot_block_open_elements(ghosts);
                active.drop_anchor_scopes();
                active.enter_block();
            }
            lower_bibliography_block(
                context,
                *index,
                valid,
                ordinal,
                active,
                trim_next_break,
            );
            state.output.push(element);
            state.last_run_outer_scope.reset();
            continue;
        }
        let is_stopped_pre = stopped_pre_segment(&element);
        let stopped_carries_anchor_close =
            is_stopped_pre && subtree_contains_anchor_close_partial(&element);
        if active.has_active_scope() && is_wikidot_aligned_image(&element) {
            element = wikidot_aligned_image_div(element);
        }
        if active.has_active_scope()
            && element.paragraph_safe()
            && contains_inline_scope_control(&element)
            && (inline_scope_controls_are_self_contained(&element) || is_stopped_pre)
        {
            lower_self_contained_inline_scope_element(
                &mut state,
                &mut source,
                element,
                valid,
                ordinal,
                active,
                trim_next_break,
                bib,
                is_stopped_pre,
                stopped_carries_anchor_close,
            );
        } else if !matches!(element, Element::Partial(_))
            && element.paragraph_safe()
            && !contains_inline_scope_control(&element)
            && !format_label_inside_segment(&element)
        {
            if state.stopped_anchor_commit
                && matches!(element, Element::LineBreak | Element::LineBreaks(_))
            {
                state.stopped_anchor_commit = false;
                flush_run(
                    &mut state.output,
                    &mut state.run,
                    active,
                    &mut state.last_run_outer_scope,
                );
                if let Some(position) = active.anchor_position() {
                    active.commit_close_no_reopen(position);
                    active.pop_istack_through_anchor();
                }
                state.output.push(element);
                state.last_run_outer_scope.reset();
                continue;
            }
            if matches!(element, Element::LineBreak | Element::LineBreaks(_))
                && matches!(state.run.last(), Some(Element::Text(text)) if text == " ")
            {
                state.run.pop();
            }
            if inline_scope_parts(&element).is_some() {
                active.apply_subtree_istack(&mut element);
            }
            if active.has_anchor_scope()
                && wikidot_element_closes_anchor_scope(&element, bib)
            {
                let closed_scored_anchor = active
                    .anchor_position()
                    .is_some_and(|position| active.scope_is_scored(position));
                let closed = wikidot_close_anchor_scope(
                    &mut state.output,
                    &mut state.run,
                    active,
                    &mut state.last_run_outer_scope,
                    false,
                );
                if closed && closed_scored_anchor {
                    active.nested_scored_anchor_closers += 1;
                }
                if closed && let Element::Footnote(reference) = &mut element {
                    reference.broke_anchor = true;
                }
            }
            state.run.push(element);
            state.run_has_content = true;
        } else if has_lowerable_children(&element)
            || (is_wikidot_heading(&element) && active.heading.wrapper.is_some())
            || matches!(
                element,
                Element::Code(_)
                    | Element::Math { .. }
                    | Element::Module(_)
                    | Element::Style(_)
                    | Element::TableOfContents { .. }
            )
            || matches!(
                &element,
                Element::List { attributes, .. }
                    if attributes
                        .get()
                        .contains_key(WIKIDOT_QUOTE_EMPTY_EXPLICIT_LIST_MARKER)
            )
        {
            lower_block_or_container_in_sequence(
                &mut state,
                &mut source,
                element,
                valid,
                ordinal,
                active,
                trim_next_break,
                bib,
                root_structural_boundary,
                segment,
                bare_root,
            );
        } else if matches!(element, Element::Iframe { .. }) && active.has_active_scope() {
            state.run.push(element);
            state.run_has_content = true;
        } else if html_joins_open_inline_scope(&element, active) {
            let artifact = wikidot_html_structural_scope_artifact(active);
            if html_line_boundary
                && artifact.is_some()
                && matches!(state.run.last(), Some(Element::LineBreak))
            {
                state.run.pop();
            }
            state.run.push(element);
            if let Some(artifact) = artifact {
                state.run.push(Element::Text(Cow::Owned(artifact)));
            }
            state.run_has_content = true;
        } else {
            if html_line_boundary
                && matches!(
                    &element,
                    Element::Html { contents, .. } if !contents.contains("[[/")
                )
                && matches!(state.run.last(), Some(Element::LineBreak))
            {
                state.run.pop();
            }
            flush_run(
                &mut state.output,
                &mut state.run,
                active,
                &mut state.last_run_outer_scope,
            );
            state.saw_block = true;
            if let Element::ClearFloat(clear_float) = element
                && active.anchor_position().is_some_and(|position| {
                    !active.scope_is_scored(position)
                        || (active.scope_has_content(position)
                            && active.scope_is_pending(position))
                })
            {
                let mut attrs = AttributeMap::new();
                attrs.insert("style", Cow::Borrowed(clear_float.wd_html_style()));
                state
                    .output
                    .push(Element::Container(Box::new(Container::new(
                        ContainerType::Div,
                        active.nested_empty_copies(),
                        attrs,
                    ))));
            } else {
                state
                    .output
                    .extend((!is_vanished_empty_div(&element)).then_some(element));
            }
            state.last_run_outer_scope.reset();
        }
    }
    state.effects.scored_span_at_end = state.effects.scored_span_closed_anywhere
        && !state.effects.scored_span_content_after;
    state.effects.scored_inner_anchor_join_at_end =
        state.effects.scored_inner_anchor_closed
            && !state.effects.scored_inner_anchor_content_after;
    flush_run(
        &mut state.output,
        &mut state.run,
        active,
        &mut state.last_run_outer_scope,
    );
    active.kill_definition_term_nested_span_scopes();
    if segment && active.any_live_unmaterialized() {
        emit_segment_copies(
            &mut state.output,
            &mut state.run,
            active,
            &mut state.last_run_outer_scope,
        );
    }
    *elements = state.output;
    state.effects
}

fn lower_bibliography_block<'t>(
    bib: &mut BibliographyLowering<'_, 't>,
    index: usize,
    valid: &BTreeSet<usize>,
    ordinal: &mut usize,
    active: &mut ActiveScopes<'t>,
    trim_next_break: &mut bool,
) {
    bib.lowered[index] = true;
    active.sync_chain_to_istack();
    let bibliography = &mut bib.bibliographies.slice_mut()[index];
    bibliography.set_title_wrappers(active.bibliography_wrappers());
    let mut reopened = Vec::with_capacity(bibliography.slice().len());
    let mut index = 0;
    while index < bibliography.slice().len() {
        let is_residual = Bibliography::is_residual(&bibliography.slice()[index].0);
        if !is_residual && index > 0 && active.has_anchor_scope() {
            bibliography.insert_residual_at(index, active.nested_empty_copies());
            active.drop_anchor_scopes();
            index += 1;
            continue;
        }
        reopened.push(active.bibliography_wrappers());
        let (_, elements) = &mut bibliography.slice_mut()[index];
        lower_sequence(
            elements,
            valid,
            ordinal,
            active,
            trim_next_break,
            &mut None,
            LowerSeqFlags {
                root_structural_boundary: false,
                segment: false,
                bare_root: false,
                after_collapsible: false,
                after_table: false,
                after_closed_block: false,
            },
        );
        eject_segment_trailing_space(elements);
        drop_empty_inline_scopes(elements);
        splice_wikidot_foster(elements);
        rewrite_block_chunk_prefix(elements, BlockChunkCtx::Block);
        index += 1;
    }
    bibliography.set_reopened_wrappers(reopened);
}

fn scope_kind_of_wrapper(wrapper: &ScopeWrapper<'_>) -> ScopeKind {
    match wrapper {
        ScopeWrapper::Container { ctype, .. } => match ctype {
            ContainerType::Size => ScopeKind::Size,
            ContainerType::Span => ScopeKind::Span,
            _ => ScopeKind::Format(
                format_kind_of(*ctype).unwrap_or(InlineFormatKind::Bold),
            ),
        },
        ScopeWrapper::Color { .. } => ScopeKind::Color,
        ScopeWrapper::Anchor { .. } => ScopeKind::Anchor,
    }
}

fn inline_scope_parts<'t>(
    element: &Element<'t>,
) -> Option<(InlineTag, ScopeWrapper<'t>)> {
    match element {
        Element::Container(container) if is_inline_scope_ctype(container.ctype()) => {
            Some((
                inline_tag_for_ctype(container.ctype()),
                ScopeWrapper::Container {
                    ctype: container.ctype(),
                    attributes: container.attributes().clone(),
                },
            ))
        }
        Element::Color(color) => {
            let ColorElement {
                color, background, ..
            } = color.as_ref();
            Some((
                InlineTag::Span,
                ScopeWrapper::Color {
                    color: color.clone(),
                    background: *background,
                },
            ))
        }
        Element::Raw(_)
        | Element::AngleRaw(_)
        | Element::Partial(PartialElement::WikidotEmptyRawSpan) => Some((
            InlineTag::Span,
            ScopeWrapper::Container {
                ctype: ContainerType::Span,
                attributes: AttributeMap::new(),
            },
        )),
        _ => None,
    }
}

fn subtree_children<'a, 't>(element: &'a Element<'t>) -> Option<&'a [Element<'t>]> {
    match element {
        Element::Container(container) => Some(container.elements()),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            Some(elements)
        }
        _ => None,
    }
}

fn subtree_children_mut<'a, 't>(
    element: &'a mut Element<'t>,
) -> Option<&'a mut [Element<'t>]> {
    match element {
        Element::Container(container) => Some(container.elements_mut()),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_mut();
            Some(elements)
        }
        _ => None,
    }
}

fn wrap_scope_elements<'t>(
    scopes: &[(ContainerType, AttributeMap<'t>)],
    mut elements: Vec<Element<'t>>,
) -> Vec<Element<'t>> {
    for (ctype, attributes) in scopes {
        elements = vec![Element::Container(Box::new(Container::new(
            *ctype,
            elements,
            attributes.clone(),
        )))];
    }
    elements
}

fn active_id_span_wrappers<'t>(
    active: &ActiveScopes<'t>,
) -> Option<Vec<(ContainerType, AttributeMap<'t>)>> {
    let mut spans = Vec::new();
    for scope in active.iter_active_rev() {
        if scope.kind == ScopeKind::Span
            && let ScopeWrapper::Container {
                ctype: ContainerType::Span,
                attributes,
            } = &scope.wrapper
            && attributes
                .get()
                .get("id")
                .is_some_and(|value| !value.is_empty())
        {
            spans.push((ContainerType::Span, attributes.clone()));
        }
    }
    (!spans.is_empty()).then_some(spans)
}

/// The outermost still-live span/size wrapper that entered the current frame
/// element's children from outside (d8-44), or `None` when no entering scope
/// survives at the call site (e.g. a heading killed it, or a math/heading
/// tabview retired it). The segment takes this single wrapper: live carries
/// only the outermost label onto tabview-adjacent segments.
fn tabview_frame_wrapper<'t>(
    active: &ActiveScopes<'t>,
) -> Option<(ContainerType, AttributeMap<'t>)> {
    let entry = active.frame_entry.as_deref()?;
    let mut position = active.outer_active_position();
    while let Some(current) = position {
        if entry.contains(&current) {
            let scope = &active.scopes[current];
            if matches!(scope.kind, ScopeKind::Span | ScopeKind::Size)
                && let ScopeWrapper::Container { ctype, attributes } = &scope.wrapper
            {
                return Some((*ctype, attributes.clone()));
            }
        }
        position = active.scopes[current].next_active;
    }
    None
}

/// Push the leading segment live keeps before a tabview inside a frame
/// element's children (d8-44), if an entering scope is live. Previous
/// element `None` (tabview first in the children) or a list/table renders a
/// space; a div/note/code renders a break; a paragraph merges into text; a
/// tabview's leading has already been emitted by the left tabview's
/// trailing rule.
fn emit_tabview_lead_segment<'t>(
    output: &mut Vec<Element<'t>>,
    active: &ActiveScopes<'t>,
) {
    let space = match output.last() {
        None => true,
        Some(Element::Container(container)) => match container.ctype() {
            ContainerType::Div | ContainerType::Note | ContainerType::Align(_) => false,
            _ => return,
        },
        Some(Element::List { .. } | Element::Table(_)) => true,
        Some(Element::Code(_)) => false,
        Some(Element::WikidotBlockFrame { .. }) => false,
        Some(_) => return,
    };
    let Some(wrapper) = tabview_frame_wrapper(active) else {
        return;
    };
    output.extend(wrap_scope_elements(
        &[wrapper],
        vec![if space {
            text!(" ")
        } else {
            Element::LineBreak
        }],
    ));
}

/// Push the trailing segment live keeps after a tabview inside a frame
/// element's children (d8-44), if an entering scope is still live after the
/// tabview lowered (a math/heading tabview retires the scope, so its tail
/// drops). The frame-edge case (`next` is `None`) is left to
/// `lower_children`, which emits it after the frame eject passes run.
fn emit_tabview_trail_segment<'t>(
    output: &mut Vec<Element<'t>>,
    next: Option<&Element<'t>>,
    active: &ActiveScopes<'t>,
) {
    let space = match next {
        None => return,
        Some(Element::Container(container)) => match container.ctype() {
            ContainerType::Div
            | ContainerType::Note
            | ContainerType::Align(_)
            | ContainerType::Header(_) => true,
            _ => return,
        },
        Some(Element::List { .. } | Element::Table(_) | Element::TabView(_)) => false,
        Some(Element::Code(_) | Element::WikidotBlockFrame { .. }) => true,
        Some(_) => return,
    };
    let Some(wrapper) = tabview_frame_wrapper(active) else {
        return;
    };
    output.extend(wrap_scope_elements(
        &[wrapper],
        vec![if space {
            text!(" ")
        } else {
            Element::LineBreak
        }],
    ));
}

fn run_merges_across_separator(output: &[Element<'_>], next: &Element<'_>) -> bool {
    if !matches!(output.last(), Some(Element::Text(text)) if text == " ") {
        return false;
    }
    let Some(previous) = output
        .len()
        .checked_sub(2)
        .and_then(|index| output.get(index))
    else {
        return false;
    };
    same_scope_wrapper(previous, next)
}

fn is_inline_scope_ctype(ctype: ContainerType) -> bool {
    matches!(
        ctype,
        ContainerType::Span
            | ContainerType::Size
            | ContainerType::Bold
            | ContainerType::Italics
            | ContainerType::Underline
            | ContainerType::Superscript
            | ContainerType::Subscript
            | ContainerType::Strikethrough
            | ContainerType::Monospace
    )
}

fn same_scope_wrapper(a: &Element<'_>, b: &Element<'_>) -> bool {
    match (a, b) {
        (Element::Container(x), Element::Container(y)) => {
            x.ctype() == y.ctype()
                && x.attributes() == y.attributes()
                && is_inline_scope_ctype(x.ctype())
        }
        (Element::Color(color_x), Element::Color(color_y)) => {
            let ColorElement {
                color: x_color,
                background: x_background,
                ..
            } = color_x.as_ref();
            let ColorElement {
                color: y_color,
                background: y_background,
                ..
            } = color_y.as_ref();
            x_color == y_color && x_background == y_background
        }
        (
            Element::Anchor {
                target: x_target,
                attributes: x_attributes,
                ..
            },
            Element::Anchor {
                target: y_target,
                attributes: y_attributes,
                ..
            },
        ) => x_target == y_target && x_attributes == y_attributes,
        _ => false,
    }
}

fn scope_children_mut<'a, 't>(element: &'a mut Element<'t>) -> &'a mut Vec<Element<'t>> {
    match element {
        Element::Container(container) => container.elements_mut(),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_mut();
            elements
        }
        Element::Anchor { elements, .. } => elements,
        _ => unreachable!("scope wrapper element"),
    }
}

fn scope_sibling_merge<'t>(previous: &mut Element<'t>, next: Element<'t>) -> bool {
    match (previous, next) {
        (Element::Container(previous), Element::Container(next))
            if previous.ctype() == next.ctype()
                && previous.attributes() == next.attributes()
                && is_inline_scope_ctype(previous.ctype()) =>
        {
            previous.elements_mut().extend(Vec::from(*next));
            true
        }
        (Element::Color(prev_color), Element::Color(next_color))
            if prev_color.color == next_color.color
                && prev_color.background == next_color.background
                && prev_color.attributes == next_color.attributes =>
        {
            let ColorElement {
                elements: previous_elements,
                ..
            } = prev_color.as_mut();
            let ColorElement {
                elements: next_elements,
                ..
            } = *next_color;
            previous_elements.extend(next_elements);
            true
        }
        (
            Element::Anchor {
                target: previous_target,
                attributes: previous_attributes,
                elements: previous_elements,
            },
            Element::Anchor {
                target: next_target,
                attributes: next_attributes,
                elements: next_elements,
            },
        ) if previous_target == &next_target
            && previous_attributes == &next_attributes =>
        {
            previous_elements.extend(*next_elements);
            true
        }
        _ => false,
    }
}

fn elements_render_empty(elements: &[Element<'_>]) -> bool {
    elements.iter().all(|element| {
        matches!(
            element,
            Element::Partial(
                PartialElement::WikidotEmptyInlineOwner
                    | PartialElement::WikidotEmptyRawSpan
            )
        )
    })
}

fn scope_wrapper_is_empty(element: &Element<'_>) -> bool {
    match element {
        Element::Container(container) => elements_render_empty(container.elements()),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            elements_render_empty(elements)
        }
        Element::Anchor { elements, .. } => elements_render_empty(elements),
        _ => false,
    }
}

fn empty_inline_scope_vanishes(element: &Element<'_>) -> bool {
    match element {
        Element::Container(container) => {
            is_inline_scope_ctype(container.ctype())
                && elements_render_empty(container.elements())
                && !((container.ctype() == ContainerType::Span
                    && container.attributes().get().contains_key("id"))
                    || (matches!(
                        container.ctype(),
                        ContainerType::Span | ContainerType::Size
                    ) && container
                        .has_internal_flag(WikidotInternalFlags::RETAIN_EMPTY_SPAN)))
                && (container
                    .attributes()
                    .get()
                    .contains_key("data-ftml-control-only-format")
                    || !container
                        .attributes()
                        .get()
                        .contains_key("data-ftml-retain-control-format"))
        }
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            elements_render_empty(elements)
        }
        _ => false,
    }
}

fn wikidot_class_style_only_retain_span(element: &Element<'_>) -> bool {
    let Element::Container(container) = element else {
        return false;
    };
    if container.ctype() != ContainerType::Span || !container.elements().is_empty() {
        return false;
    }
    let attributes = container.attributes().get();
    container.has_internal_flag(WikidotInternalFlags::RETAIN_EMPTY_SPAN)
        && attributes
            .keys()
            .any(|key| key.as_ref() == "class" || key.as_ref() == "style")
        && attributes
            .keys()
            .all(|key| matches!(key.as_ref(), "class" | "style"))
}

fn wikidot_colon_definition_shell_before(
    elements: &[Element],
    target: usize,
) -> Option<usize> {
    let mut cursor = target;
    if cursor > 0 && matches!(elements[cursor - 1], Element::LineBreak) {
        cursor -= 1;
    }
    (cursor >= 3
        && is_break_only_span(&elements[cursor - 1])
        && matches!(elements[cursor - 2], Element::DefinitionList(_))
        && is_break_only_span(&elements[cursor - 3]))
    .then(|| cursor - 1)
}

fn suppress_wikidot_colon_definition_empty_span_retains(elements: &mut Vec<Element>) {
    for element in elements.iter_mut() {
        visit_children_mut(element, &mut |children| {
            suppress_wikidot_colon_definition_empty_span_retains(children);
        });
    }
    let mut index = 0;
    while index < elements.len() {
        let trailing_break_after_shell =
            matches!(elements[index], Element::LineBreak) && index + 1 == elements.len();
        if !wikidot_class_style_only_retain_span(&elements[index])
            && !trailing_break_after_shell
        {
            index += 1;
            continue;
        }
        let Some(shell_index) = wikidot_colon_definition_shell_before(elements, index)
        else {
            index += 1;
            continue;
        };

        let mut end = index + 1;
        while end < elements.len() && wikidot_class_style_only_retain_span(&elements[end])
        {
            end += 1;
        }
        let replacement = Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::LineBreak],
            AttributeMap::new(),
        )));
        elements.splice(shell_index..end, [replacement]);
        index = shell_index + 1;
    }
}

fn drop_empty_inline_scopes(elements: &mut Vec<Element>) {
    drop_empty_inline_scopes_inner(elements, false);
}

fn element_is_inline_scope_boundary(element: &Element) -> bool {
    match element {
        Element::Container(container) => matches!(
            container.ctype(),
            ContainerType::Bold
                | ContainerType::Italics
                | ContainerType::Monospace
                | ContainerType::Strikethrough
                | ContainerType::Superscript
                | ContainerType::Subscript
                | ContainerType::Underline
                | ContainerType::Span
                | ContainerType::Size
        ),
        Element::Color { .. } | Element::Anchor { .. } => true,
        _ => false,
    }
}

fn drop_empty_inline_scopes_inner(
    elements: &mut Vec<Element>,
    inside_inline_scope: bool,
) {
    hoist_closed_container_leading_spaces(elements, !inside_inline_scope);
    for element in elements.iter_mut() {
        let child_inside_inline_scope =
            inside_inline_scope || element_is_inline_scope_boundary(element);
        visit_children_mut(element, &mut |children| {
            drop_empty_inline_scopes_inner(children, child_inside_inline_scope)
        });
        strip_leading_run_for_block_parent(element);
        if let Element::DefinitionList(items) = element {
            for item in items {
                while let Some(Element::Text(text)) = item.key_elements.last_mut() {
                    let trimmed_len = text.trim_end_matches([' ', '\t']).len();
                    if trimmed_len == text.len() {
                        break;
                    }
                    if trimmed_len == 0 {
                        item.key_elements.pop();
                    } else {
                        text.to_mut().truncate(trimmed_len);
                        break;
                    }
                }
                while let Some(Element::Text(text)) = item.value_elements.first_mut() {
                    let trimmed = text.trim_start_matches([' ', '\t']);
                    if trimmed.len() == text.len() {
                        break;
                    }
                    if trimmed.is_empty() {
                        item.value_elements.remove(0);
                    } else {
                        *text = Cow::Owned(trimmed.to_owned());
                        break;
                    }
                }
            }
        }
    }
    hoist_closed_container_leading_spaces(elements, !inside_inline_scope);
    let mut index = 0;
    while index < elements.len() {
        if empty_inline_scope_vanishes(&elements[index])
            || emptied_block_vanishes(&elements[index])
        {
            let dropped_color = matches!(&elements[index], Element::Color { .. });
            let dropped_empty_mono = matches!(
                &elements[index],
                Element::Container(container)
                    if container.ctype() == ContainerType::Monospace
                        && container.elements().is_empty()
                        && container
                            .attributes()
                            .get()
                            .contains_key(WIKIDOT_WS_MONO_VANISH_MARKER)
            );
            let before_clear_float =
                matches!(elements.get(index + 1), Some(Element::ClearFloat(_)));
            let forward_deletes = (dropped_color || dropped_empty_mono)
                && vanished_scope_deletes_preceding_run(elements, index);
            elements.remove(index);
            if (dropped_color || dropped_empty_mono || before_clear_float) && index > 0 {
                let preceding_is_text = matches!(&elements[index - 1], Element::Text(_));
                if !preceding_is_text || forward_deletes || before_clear_float {
                    strip_vanish_run_tail(&mut elements[index - 1]);
                    if matches!(
                        &elements[index - 1],
                        Element::Text(text) if text.is_empty()
                    ) || empty_inline_scope_vanishes(&elements[index - 1])
                    {
                        elements.remove(index - 1);
                        index -= 1;
                    }
                }
            }
            merge_space_across_vanished(elements, index);
        } else if index + 1 < elements.len()
            && is_separator_run(&elements[index])
            && is_separator_run(&elements[index + 1])
        {
            elements.remove(index + 1);
            elements[index] = Element::Text(Cow::Borrowed(" "));
        } else {
            index += 1;
        }
    }
    for element in elements.iter_mut() {
        if let Element::Container(container) = element {
            container
                .attributes_mut()
                .remove(crate::tree::WIKIDOT_DIV_CROSSED_NOTE_EMPTY_MARKER);
        }
    }
}

fn is_separator_run(element: &Element) -> bool {
    matches!(element, Element::Text(text) if !text.is_empty() && text.chars().all(|c| c == ' ' || c == '\t'))
}

fn hoist_closed_container_leading_spaces(
    elements: &mut Vec<Element>,
    skip_leading_owners: bool,
) {
    let mut index = 0;
    while index < elements.len() {
        let separator_at = match &elements[index] {
            Element::Container(container)
                if matches!(
                    container.ctype(),
                    ContainerType::Bold
                        | ContainerType::Italics
                        | ContainerType::Monospace
                        | ContainerType::Strikethrough
                        | ContainerType::Superscript
                        | ContainerType::Subscript
                        | ContainerType::Underline
                ) =>
            {
                if skip_leading_owners {
                    // A vanished empty raw owner may precede the
                    // separator run (the owner partial renders nothing);
                    // the run after it still hoists (REFCORR351 k04).
                    // Only at block level: inside another inline scope
                    // the owner is a crossed-scope remnant and the run
                    // is authored content (strikethrough crossed-space
                    // fixtures).
                    container
                        .elements()
                        .iter()
                        .position(|element| {
                            !matches!(
                                element,
                                Element::Partial(
                                    PartialElement::WikidotEmptyInlineOwner
                                        | PartialElement::WikidotEmptyRawSpan
                                )
                            )
                        })
                        .filter(|&position| {
                            is_separator_run(&container.elements()[position])
                        })
                } else if container.elements().first().is_some_and(is_separator_run) {
                    Some(0)
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some(position) = separator_at {
            let Element::Container(container) = &mut elements[index] else {
                unreachable!("hoist check requires a container");
            };
            container.elements_mut().remove(position);
            elements.insert(index, Element::Text(Cow::Borrowed(" ")));
        }
        index += 1;
    }
}

fn strip_vanish_run_tail(element: &mut Element) {
    match element {
        Element::Text(_) => strip_trailing_separators(element),
        Element::Container(container)
            if matches!(container.ctype(), ContainerType::Span | ContainerType::Size) =>
        {
            strip_scope_run_tail(container.elements_mut());
        }
        Element::Anchor { elements, .. } => {
            strip_scope_run_tail(elements);
        }
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_mut();
            strip_scope_run_tail(elements);
        }
        _ => {}
    }
}

fn strip_scope_run_tail(elements: &mut Vec<Element>) {
    if let Some(last) = elements.last_mut() {
        strip_vanish_run_tail(last);
    }
    while elements.last().is_some_and(|element| {
        matches!(element, Element::Text(text) if text.is_empty())
            || empty_inline_scope_vanishes(element)
    }) {
        elements.pop();
    }
}

fn vanished_scope_deletes_preceding_run(elements: &[Element], index: usize) -> bool {
    let mut next = index + 1;
    while next < elements.len()
        && matches!(
            &elements[next],
            Element::Color(color)
                if elements_render_empty(&color.elements)
        )
    {
        next += 1;
    }
    match elements.get(next) {
        None => true,
        Some(Element::LineBreak | Element::LineBreaks(_)) => true,
        Some(Element::Text(text)) if text.chars().all(|c| c == '\n' || c == '\r') => true,
        Some(Element::Text(text)) => text.chars().all(|c| c == ' ' || c == '\t'),
        Some(_) => false,
    }
}

fn strip_leading_run_for_block_parent(element: &mut Element) {
    match element {
        Element::Container(container)
            if container.ctype() == ContainerType::Paragraph =>
        {
            if !container
                .attributes()
                .get()
                .contains_key(WIKIDOT_CENTER_MONO_LEADING_SPACE_MARKER)
            {
                strip_leading_separators(container.elements_mut());
            }
        }
        Element::Table(table) => {
            for row in &mut table.rows {
                for cell in &mut row.cells {
                    strip_leading_separators(&mut cell.elements);
                }
            }
        }
        _ => {}
    }
}

fn strip_leading_separators(elements: &mut Vec<Element>) {
    let Some(Element::Text(text)) = elements.first() else {
        return;
    };
    let stripped = text.trim_start_matches([' ', '\t']);
    if stripped.len() == text.len() || text.len() - stripped.len() >= 4 {
        return;
    }
    if stripped.is_empty() {
        elements.remove(0);
    } else {
        elements[0] = Element::Text(Cow::Owned(stripped.to_owned()));
    }
}

fn strip_trailing_separators(element: &mut Element) {
    if let Element::Text(text) = element {
        let keep = text.trim_end_matches([' ', '\t']).len();
        text.to_mut().truncate(keep);
    }
}

fn strip_trailing_run_before_newline_tail(elements: &mut Vec<Element>) {
    let mut index = elements.len();
    while index > 0 {
        match &elements[index - 1] {
            Element::Text(text) if text.chars().all(|c| c == '\n' || c == '\r') => {
                index -= 1;
            }
            Element::Text(_) => {
                strip_trailing_separators(&mut elements[index - 1]);
                if matches!(
                    &elements[index - 1],
                    Element::Text(text) if text.is_empty()
                ) {
                    elements.remove(index - 1);
                }
                return;
            }
            _ => return,
        }
    }
}

fn spaced_allocation_is_space_text(element: &Element<'_>) -> bool {
    matches!(element, Element::Text(text) if !text.is_empty()
        && text.bytes().all(|b| matches!(b, b' ' | b'\t')))
}

fn spaced_allocation_is_discarded(element: &Element<'_>) -> bool {
    matches!(element, Element::Delayed(delayed) if delayed.is_discarded_control_boundary())
}

/// Scan a leading run of empty inline units in a pre-lowering sequence.
/// A unit is an authored empty span/size pair (open/close partials, or an
/// already-assembled empty span/size container), an empty raw owner
/// partial, or an empty raw / angle-raw element. Returns the unit count,
/// whether a space sat between two units, whether the last unit carried
/// an internal space, the index just past the run, and the index of the
/// separator space that trailed the run (a space-only text after the last
/// unit, before any further content), if any.
struct LeadingEmptyUnits {
    units: usize,
    saw_space_between: bool,
    last_internal_ws: bool,
    end: usize,
    trailing_separator: Option<usize>,
}

fn scan_leading_empty_units(elements: &[Element<'_>]) -> LeadingEmptyUnits {
    fn open_kind(element: &Element<'_>) -> Option<bool> {
        // Returns Some(is_span) for span/size open partials.
        match element {
            Element::Partial(PartialElement::InlineSpanOpen(..)) => Some(true),
            Element::Partial(PartialElement::InlineSizeOpen(..)) => Some(false),
            _ => None,
        }
    }
    fn close_matches(element: &Element<'_>, is_span: bool) -> bool {
        match element {
            Element::Partial(PartialElement::InlineSpanClose(_)) => is_span,
            Element::Partial(PartialElement::InlineSizeClose(_)) => !is_span,
            _ => false,
        }
    }
    let mut units = 0usize;
    let mut saw_space_between = false;
    let mut last_internal_ws = false;
    let mut pending_space = false;
    let mut trailing_separator = None;
    let mut idx = 0usize;
    while idx < elements.len() {
        let element = &elements[idx];
        if spaced_allocation_is_discarded(element) {
            idx += 1;
            continue;
        }
        if spaced_allocation_is_space_text(element) {
            if units > 0 {
                pending_space = true;
                trailing_separator = Some(idx);
            }
            idx += 1;
            continue;
        }
        // A complete unit: raw owner / empty raw element / assembled
        // empty span or size container / span-size partial pair.
        let mut unit_end = None;
        let mut internal_ws = false;
        if matches!(
            element,
            Element::Partial(
                PartialElement::WikidotEmptyInlineOwner
                    | PartialElement::WikidotEmptyRawSpan
            )
        ) || matches!(
            element,
            Element::Raw(text) | Element::AngleRaw(text) if text.is_empty()
        ) || matches!(
            element,
            Element::Container(container)
                if matches!(
                    container.ctype(),
                    ContainerType::Span | ContainerType::Size
                ) && container
                    .elements()
                    .iter()
                    .all(|child| spaced_allocation_is_space_text(child)
                        || spaced_allocation_is_discarded(child))
        ) {
            unit_end = Some(idx + 1);
        } else if let Some(is_span) = open_kind(element) {
            internal_ws = matches!(
                element,
                Element::Partial(PartialElement::InlineSpanOpen(_, head, _))
                    if head.ends_with([' ', '\t'])
            );
            let mut next = idx + 1;
            while next < elements.len() && spaced_allocation_is_discarded(&elements[next])
            {
                next += 1;
            }
            if next < elements.len() && spaced_allocation_is_space_text(&elements[next]) {
                internal_ws = true;
                next += 1;
                while next < elements.len()
                    && spaced_allocation_is_discarded(&elements[next])
                {
                    next += 1;
                }
            }
            if next < elements.len() && close_matches(&elements[next], is_span) {
                unit_end = Some(next + 1);
            }
        }
        let Some(next_idx) = unit_end else {
            break;
        };
        if pending_space {
            saw_space_between = true;
        }
        pending_space = false;
        trailing_separator = None;
        units += 1;
        last_internal_ws = internal_ws;
        idx = next_idx;
    }
    LeadingEmptyUnits {
        units,
        saw_space_between,
        last_internal_ws,
        end: idx,
        trailing_separator: if pending_space {
            trailing_separator
        } else {
            None
        },
    }
}

/// Whether a pre-lowering sequence is a spaced empty-inline allocation:
/// two or more empty inline units with a space between them or inside
/// the last one (REFCORR351). Mirrors the gather-level predicate in the
/// paragraph stack for sequences lowered as child bodies.
fn sequence_is_spaced_empty_inline_allocation(elements: &[Element<'_>]) -> bool {
    let scan = scan_leading_empty_units(elements);
    scan.end == elements.len()
        && scan.units >= 2
        && (scan.saw_space_between || scan.last_internal_ws)
}

/// Remove the separator space trailing a leading run of vanished empty
/// inline units when real text content follows: live drops the space
/// after a vanished empty owner at the start of a body (REFCORR351 k04,
/// i05). The units themselves are consumed by the lowering; only their
/// trailing separator is removed here.
fn strip_space_after_leading_vanished_units(elements: &mut Vec<Element<'_>>) {
    let scan = scan_leading_empty_units(elements);
    if scan.units == 0 {
        return;
    }
    let Some(separator) = scan.trailing_separator else {
        return;
    };
    if scan.end >= elements.len() {
        return;
    }
    if matches!(
        &elements[scan.end],
        Element::Text(text) if !text.trim().is_empty()
    ) {
        elements.remove(separator);
    }
}

/// Anchor bodies are lowered as scopes in the enclosing stream rather
/// than as child sequences, so the leading-vanish strip above cannot
/// see inside them. Apply the same strip to an anchor whose body starts
/// with vanished empty units followed by a separator and real text
/// (REFCORR351 k04).
fn strip_space_after_vanished_units_in_anchors(elements: &mut Vec<Element<'_>>) {
    let mut idx = 0;
    while idx < elements.len() {
        let strip_at = if matches!(
            elements[idx],
            Element::Partial(PartialElement::InlineAnchorOpen(..))
        ) {
            let scan = scan_leading_empty_units(&elements[idx + 1..]);
            let separator = scan.trailing_separator.filter(|_| scan.units > 0);
            let content_idx = idx + 1 + scan.end;
            match separator {
                Some(separator)
                    if content_idx < elements.len()
                        && matches!(
                            &elements[content_idx],
                            Element::Text(text) if !text.trim().is_empty()
                        ) =>
                {
                    Some(idx + 1 + separator)
                }
                _ => None,
            }
        } else {
            None
        };
        if let Some(strip_at) = strip_at {
            elements.remove(strip_at);
        }
        idx += 1;
    }
}

fn drop_vanished_paragraphs(elements: &mut Vec<Element>) {
    for element in elements.iter_mut() {
        if let Element::Container(container) = element {
            container
                .attributes_mut()
                .remove(WIKIDOT_CENTERED_DIV_CLOSE_PARAGRAPH_MARKER);
            container
                .attributes_mut()
                .remove(WIKIDOT_CENTERED_RUN_PARAGRAPH_MARKER);
            container
                .attributes_mut()
                .remove(WIKIDOT_CENTER_MONO_LEADING_SPACE_MARKER);
        }
        visit_children_mut(element, &mut |children| drop_vanished_paragraphs(children));
        if let Element::List { items, .. } = element {
            drop_vanished_list_items(items);
            strip_control_only_list_item_markers(items);
        }
    }
    elements.retain(|element| !vanished_block(element));
    for element in elements.iter_mut() {
        if let Element::Container(container) = element {
            container
                .attributes_mut()
                .remove(WIKIDOT_CONTROL_ONLY_PARAGRAPH_MARKER);
            container.clear_internal_flag(WikidotInternalFlags::RETAIN_EMPTY_SPAN);
            container
                .attributes_mut()
                .remove(WIKIDOT_PRESERVE_TRAILING_SPACE_MARKER);
            container
                .attributes_mut()
                .remove("data-ftml-retain-control-format");
            container
                .attributes_mut()
                .remove("data-ftml-control-only-format");
        } else if let Element::Color(color) = element {
            let ColorElement { attributes, .. } = color.as_mut();
            attributes.remove(WIKIDOT_PRESERVE_TRAILING_SPACE_MARKER);
        }
    }
}

fn drop_vanished_list_items(items: &mut Vec<ListItem>) {
    for item in items.iter_mut() {
        if let ListItem::SubList { element } = item
            && let Element::List { items, .. } = &mut **element
        {
            drop_vanished_list_items(items);
        }
    }
    items.retain(|item| !vanished_list_item(item));
}

fn all_whitespace_text(elements: &[Element]) -> bool {
    elements.iter().all(|child| {
        matches!(child, Element::Text(text) if text.chars().all(|c| matches!(c as u32, 32 | 9 | 10 | 13)))
    })
}

fn vanished_block(element: &Element) -> bool {
    match element {
        Element::Container(container) => {
            matches!(
                container.ctype(),
                ContainerType::Paragraph | ContainerType::Blockquote
            ) && container.attributes().get().is_empty()
                && !container
                    .attributes()
                    .get()
                    .contains_key(WIKIDOT_CONTROL_ONLY_PARAGRAPH_MARKER)
                && all_whitespace_text(container.elements())
        }
        // An unclosed list renders live's intentionally truncated output
        // (an empty open `<ul>`), not a vanished block (LT46 s-family).
        Element::List {
            items,
            attributes,
            wikidot_unclosed,
            ..
        } => items.is_empty() && !wikidot_unclosed && attributes.is_effectively_empty(),
        _ => false,
    }
}

fn vanished_list_item(item: &ListItem) -> bool {
    match item {
        ListItem::Elements {
            attributes,
            elements,
        } => {
            attributes
                .get()
                .keys()
                .all(|key| key.as_ref() == crate::tree::WIKIDOT_NEVER_CLOSE_LIST_MARKER)
                && !attributes
                    .get()
                    .contains_key(crate::tree::WIKIDOT_CONTROL_ONLY_LIST_ITEM_MARKER)
                && all_whitespace_text(elements)
        }
        ListItem::SubList { element } => vanished_block(element),
    }
}

fn emptied_block_vanishes(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Container(container)
            if matches!(
                container.ctype(),
                ContainerType::Paragraph | ContainerType::Div
            ) && container.attributes().is_effectively_empty()
                && container.elements().is_empty()
    ) || matches!(
        element,
        Element::WikidotBlockFrame(frame)
            if frame.collapsible_link.is_none()
                && frame.attributes.is_effectively_empty()
                && frame.children.is_empty()
    )
}

fn merge_space_across_vanished(elements: &mut Vec<Element>, index: usize) {
    if index == 0 || index >= elements.len() {
        return;
    }
    let previous_ends_space = matches!(
        &elements[index - 1],
        Element::Text(text) if text.ends_with(' ')
    );
    let next_starts_space = matches!(
        &elements[index],
        Element::Text(text) if text.starts_with(' ')
    );
    if !previous_ends_space || !next_starts_space {
        return;
    }
    let Element::Text(text) = &mut elements[index] else {
        unreachable!();
    };
    let stripped: String = text.chars().skip(1).collect();
    if stripped.is_empty() {
        elements.remove(index);
    } else {
        *text = Cow::Owned(stripped);
    }
}

fn mark_preserve_trailing_space(element: &mut Element<'_>) {
    match element {
        Element::Container(container) => {
            container
                .attributes_mut()
                .insert(WIKIDOT_PRESERVE_TRAILING_SPACE_MARKER, Cow::Borrowed(""));
        }
        Element::Color(color) => {
            let ColorElement { attributes, .. } = color.as_mut();
            attributes.insert(WIKIDOT_PRESERVE_TRAILING_SPACE_MARKER, Cow::Borrowed(""));
        }
        _ => {}
    }
}

fn strip_scope_trailing_space(element: &mut Element<'_>) -> bool {
    match element {
        Element::Container(container) if is_inline_scope_ctype(container.ctype()) => {
            if container
                .attributes()
                .get()
                .contains_key(WIKIDOT_PRESERVE_TRAILING_SPACE_MARKER)
            {
                return false;
            }
            strip_trailing_space_from_vec(container.elements_mut())
        }
        Element::Color(color) => {
            let ColorElement {
                elements,
                attributes,
                ..
            } = color.as_mut();
            if attributes
                .get()
                .contains_key(WIKIDOT_PRESERVE_TRAILING_SPACE_MARKER)
            {
                return false;
            }
            strip_trailing_space_from_vec(elements)
        }
        Element::Anchor { elements, .. } => strip_trailing_space_from_vec(elements),
        _ => false,
    }
}

fn is_cell_closer_residual_text(text: &str) -> bool {
    let trimmed = text.trim_end_matches(['\n', '\r']);
    trimmed.eq_ignore_ascii_case("[[/cell]]")
        || trimmed.eq_ignore_ascii_case("[[/hcell]]")
        || ends_with_ignore_ascii_case(trimmed, "[[/cell]]")
        || ends_with_ignore_ascii_case(trimmed, "[[/hcell]]")
}

fn ends_with_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    let start = h.len().saturating_sub(n.len());
    h[start..].eq_ignore_ascii_case(n)
}

fn strip_trailing_space_from_vec_preserving_residual_newline(
    elements: &mut Vec<Element<'_>>,
) {
    if let Some(Element::Text(text)) = elements.last()
        && text.ends_with('\n')
        && is_cell_closer_residual_text(text)
    {
        let t = text.as_ref();
        let without_final_nl = t
            .strip_suffix("\r\n")
            .or_else(|| t.strip_suffix('\n'))
            .unwrap_or(t);
        let trimmed = without_final_nl.trim_end_matches([' ', '\t', '\r']);
        let suffix = &t[without_final_nl.len()..];
        let new_text = format!("{}{}", trimmed, suffix);
        if new_text != t
            && let Some(Element::Text(text)) = elements.last_mut()
        {
            *text = std::borrow::Cow::Owned(new_text);
        }
        return;
    }
    strip_trailing_space_from_vec(elements);
}

fn strip_trailing_space_from_vec(elements: &mut Vec<Element<'_>>) -> bool {
    if elements.len() >= 2
        && matches!(elements.iter().rev().nth(1), Some(Element::LineBreak))
        && matches!(elements.last(), Some(Element::Text(text)) if text.chars().all(|c| c == '\n' || c == '\r'))
    {
        return false;
    }
    let mut stripped = false;
    loop {
        match elements.last_mut() {
            Some(Element::Text(text)) => {
                let keep = text.trim_end_matches([' ', '\n', '\t', '\r']).len();
                if keep == text.len() {
                    break;
                }
                stripped = true;
                if keep == 0 {
                    elements.pop();
                } else {
                    text.to_mut().truncate(keep);
                    break;
                }
            }
            Some(element) => {
                let inner = strip_scope_trailing_space(element);
                if inner && scope_wrapper_is_empty(element) {
                    elements.pop();
                }
                stripped |= inner;
                break;
            }
            None => break,
        }
    }
    stripped
}

fn drop_segment_trailing_space(elements: &mut Vec<Element<'_>>) {
    if let Some(Element::Anchor {
        elements: inner, ..
    }) = elements.last_mut()
    {
        strip_trailing_space_from_vec(inner);
        return;
    }
    let stripped = match elements.last_mut() {
        Some(element) => strip_scope_trailing_space(element),
        None => false,
    };
    if stripped && elements.last().is_some_and(scope_wrapper_is_empty) {
        elements.pop();
    }
    strip_trailing_run_before_newline_tail(elements);
}

fn eject_segment_trailing_space(elements: &mut Vec<Element<'_>>) {
    if let Some(Element::Anchor {
        elements: inner, ..
    }) = elements.last_mut()
    {
        strip_trailing_space_from_vec(inner);
        return;
    }
    let stripped = match elements.last_mut() {
        Some(element) => strip_scope_trailing_space(element),
        None => false,
    };
    if stripped {
        if elements.last().is_some_and(scope_wrapper_is_empty) {
            elements.pop();
        }
        elements.push(text!(" "));
    }
}

fn wikidot_html_structural_scope_artifact(active: &ActiveScopes<'_>) -> Option<String> {
    for scope in active.iter_active_rev() {
        if !matches!(scope.kind, ScopeKind::Span | ScopeKind::Size)
            || !scope.lifecycle.ever_materialized
        {
            continue;
        }
        let ScopeWrapper::Container { attributes, .. } = &scope.wrapper else {
            continue;
        };
        let mut serialized = String::new();
        if attributes
            .get()
            .get("id")
            .is_some_and(|value| !value.is_empty())
        {
            serialized.push_str("<span");
            for (key, value) in attributes.ordered_entries_wikidot() {
                if key.starts_with("data-ftml-") {
                    continue;
                }
                serialized.push(' ');
                serialized.push_str(key);
                serialized.push_str("=\"");
                for character in value.chars() {
                    match character {
                        '&' => serialized.push_str("&amp;"),
                        '"' => serialized.push_str("&quot;"),
                        '<' => serialized.push_str("&lt;"),
                        '>' => serialized.push_str("&gt;"),
                        _ => serialized.push(character),
                    }
                }
                serialized.push('\"');
            }
            serialized.push_str("></span>");
        }
        return Some(format!(
            "{}{serialized}",
            crate::tree::WIKIDOT_HTML_SCOPE_ARTIFACT_MARKER
        ));
    }
    None
}

fn html_joins_open_inline_scope(
    element: &Element<'_>,
    active: &ActiveScopes<'_>,
) -> bool {
    matches!(element, Element::Html { .. })
        && active.iter_active_rev().any(|scope| {
            matches!(
                scope.kind,
                ScopeKind::Size
                    | ScopeKind::Span
                    | ScopeKind::Anchor
                    | ScopeKind::Format(_)
            )
        })
}

fn is_wikidot_aligned_image(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Image(image) if image.alignment.is_some()
    )
}

fn is_wikidot_reopened_heading_image_div(element: &Element<'_>) -> bool {
    let Element::Container(container) = element else {
        return false;
    };
    container.ctype() == ContainerType::Div
        && matches!(
            container.elements().first(),
            Some(Element::Container(child))
                if matches!(child.ctype(), ContainerType::Header(_))
                    && child
                        .attributes()
                        .get()
                        .contains_key(WIKIDOT_HEADING_REOPEN_MARKER)
        )
}

fn wikidot_aligned_image_div<'t>(element: Element<'t>) -> Element<'t> {
    let Element::Image(mut img) = element else {
        return element;
    };
    let Some(align) = img.alignment.take() else {
        return Element::Image(img);
    };
    let mut div_attributes = AttributeMap::new();
    div_attributes.insert("class", align.wikidot_image_container_class());
    let inner = Element::Image(img);
    Element::Container(Box::new(Container::new(
        ContainerType::Div,
        vec![inner],
        div_attributes,
    )))
}

fn is_block_boundary(element: &Element<'_>) -> bool {
    !matches!(element, Element::List { .. })
        && parent_is_block_segment(element)
        && !matches!(
            element,
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
        )
}

fn subtree_contains_block_math_or_heading(element: &Element<'_>) -> bool {
    if matches!(element, Element::Math { .. })
        || matches!(
            element,
            Element::Container(container)
                if matches!(container.ctype(), ContainerType::Header(_))
        )
    {
        return true;
    }
    let mut found = false;
    visit_children(element, &mut |children| {
        for child in children {
            if !found && subtree_contains_block_math_or_heading(child) {
                found = true;
            }
        }
    });
    found
}

fn has_lowerable_children(element: &Element<'_>) -> bool {
    let mut found = false;
    visit_children(element, &mut |_| found = true);
    found
}

fn parent_is_block_segment(element: &Element<'_>) -> bool {
    match element {
        Element::Container(container) => matches!(
            container.ctype(),
            ContainerType::Div
                | ContainerType::Paragraph
                | ContainerType::Blockquote
                | ContainerType::Note
                | ContainerType::Align(_)
        ),
        Element::Collapsible { .. }
        | Element::List { .. }
        | Element::Table(_)
        | Element::TabView(_)
        | Element::WikidotBlockFrame { .. }
        | Element::Code(_)
        | Element::Math { .. }
        | Element::Module(_)
        | Element::Style(_)
        | Element::DefinitionList(_) => true,
        Element::Partial(partial) => matches!(
            partial,
            PartialElement::ListItem(_)
                | PartialElement::TableRow(_)
                | PartialElement::TableCell(_)
                | PartialElement::Tab(_)
        ),
        _ => false,
    }
}

fn element_is_whitespace_only(element: &Element<'_>) -> bool {
    match element {
        Element::Text(text) => text.trim().is_empty(),
        Element::Container(container) => {
            container.elements().iter().all(element_is_whitespace_only)
        }
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            elements.iter().all(element_is_whitespace_only)
        }
        _ => false,
    }
}

fn trim_run_trailing_space(run: &mut Vec<Element<'_>>) -> bool {
    let mut trimmed = false;
    while let Some(Element::Text(text)) = run.last_mut() {
        let length = text.trim_end_matches(' ').len();
        if length == text.len() {
            break;
        }
        trimmed = true;
        text.to_mut().truncate(length);
        if text.is_empty() {
            run.pop();
        } else {
            break;
        }
    }
    trimmed
}

/// Whether this element is a Wikidot clear-float div container.
fn is_wikidot_clear_float_div(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Container(container)
            if container.ctype() == ContainerType::Div
                && container.attributes().get().get("style").is_some_and(|style| {
                    matches!(
                        style.as_ref(),
                        "clear:left; height: 0px; font-size: 1px"
                            | "clear:right; height: 0px; font-size: 1px"
                            | "clear:both; height: 0px; font-size: 1px"
                    )
                })
    )
}

/// Whether this element is a Wikidot heading container.
fn wikidot_scored_anchor_ends_at_block(element: &Element<'_>) -> bool {
    matches!(element, Element::HorizontalRule | Element::ClearFloat(_))
        || is_wikidot_heading(element)
        || is_wikidot_clear_float_div(element)
        || matches!(
            element,
            Element::Container(container)
                if container.ctype() == ContainerType::Blockquote
        )
}

fn is_wikidot_heading(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Container(container)
            if matches!(container.ctype(), ContainerType::Header(_))
    )
}

/// A heading block start closes every open element but keeps the inline stack,
/// so an inline scope crossing into a heading is closed before the heading and
/// the label reopens it inside the heading. Live's closed copy carries the
/// scope's pending run plus two
/// block-edge breaks (muse-probe-fu82b-li-cross-anchorline-text:
/// `<li>x<br><a href>Y<br><br></a><h1>...`; `li-cross-span` shows the same for
/// a span). Lowering keeps the scope active into the label, so only the
/// in-heading copy existed; in the div/root case the preceding paragraph
/// already materialises the copy (`emit_segment_copies`), which is why those
/// shapes match.
fn emit_heading_inline_closure<'t>(
    output: &mut Vec<Element<'t>>,
    run: &mut Vec<Element<'t>>,
    active: &mut ActiveScopes<'t>,
    last_run_outer_scope: &mut RunMergeState,
) {
    let positions = active.active_positions();
    let crossing: Vec<usize> = positions
        .iter()
        .copied()
        .filter(|position| Some(*position) != active.heading.wrapper)
        .collect();
    let Some(&innermost) = crossing.last() else {
        return;
    };
    if let Some(entry) = active.frame_entry.as_deref()
        && entry.contains(&innermost)
    {
        return;
    }
    let materialized = crossing.iter().any(|position| {
        active.scope_materialized(*position) || active.scope_is_pending(*position)
    });
    if materialized {
        // The crossing scope already emitted its closed copy (the line-end
        // flush): live ends that copy with the two block-edge breaks.
        if !run.is_empty() {
            flush_run(output, run, active, last_run_outer_scope);
        }
        let tag = active.scopes[innermost].wrapper.tag();
        let Some(last) = output.last_mut() else {
            return;
        };
        if element_wrapper_tag(last) == Some(tag) {
            top_up_closed_copy_breaks(last, 2);
        }
        return;
    }
    if !run.is_empty() {
        // The pending run is the crossing scope's content: flush_run wraps it
        // (trimming and merging as usual), and live ends that closed copy with
        // the two block-edge breaks.
        flush_run(output, run, active, last_run_outer_scope);
        output
            .last_mut()
            .into_iter()
            .for_each(|last| top_up_closed_copy_breaks(last, 2));
        return;
    }
    let mut closed: Vec<Element<'t>> = vec![Element::LineBreak, Element::LineBreak];
    for entry in crossing.iter().rev() {
        closed = vec![active.scopes[*entry].wrapper.wrap(closed)];
    }
    output.extend(closed);
    last_run_outer_scope.reset();
}

/// A list item's block end reopens the inline stack (Wikidot keeps it across
/// block boundaries), so a scope the heading barrier pended is materialised as
/// an empty copy in its own paragraph after the h1 — live
/// aw-anchor-close-on-heading: `<li>x<br><a><br><br></a><h1>…</h1><p><a></a></p></li>`.
/// The heading wrapper span is the heading's own label layer and closes with
/// the heading, so it is not part of the reopened copy (the post-list segment
/// reopens it separately). Items whose pended scope was closed again in the
/// item (a closer line after the heading) emit nothing: nothing is pending.
fn emit_item_end_reopened_copy<'t>(
    children: &mut Vec<Element<'t>>,
    active: &mut ActiveScopes<'t>,
) {
    let positions = active.active_positions();
    let crossing: Vec<usize> = positions
        .iter()
        .copied()
        .filter(|position| {
            Some(*position) != active.heading.wrapper
                && active.scope_is_pending(*position)
        })
        .collect();
    if crossing.is_empty() {
        return;
    }
    let mut copy: Vec<Element<'t>> = Vec::new();
    for entry in crossing.iter().rev() {
        copy = vec![active.scopes[*entry].wrapper.wrap(copy)];
    }
    for position in crossing {
        active.scopes[position].lifecycle.afterlife = true;
    }
    children.push(Element::Container(Box::new(Container::new(
        ContainerType::Paragraph,
        copy,
        AttributeMap::new(),
    ))));
}

fn element_wrapper_tag(element: &Element<'_>) -> Option<InlineTag> {
    match element {
        Element::Anchor { .. } => Some(InlineTag::Anchor),
        Element::Color { .. } => Some(InlineTag::Span),
        Element::Container(container) if is_inline_scope_ctype(container.ctype()) => {
            Some(inline_tag_for_ctype(container.ctype()))
        }
        _ => None,
    }
}

fn wrapper_elements_mut<'a, 't>(
    element: &'a mut Element<'t>,
) -> Option<&'a mut Vec<Element<'t>>> {
    match element {
        Element::Container(container) if is_inline_scope_ctype(container.ctype()) => {
            Some(container.elements_mut())
        }
        Element::Anchor { elements, .. } => Some(elements),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_mut();
            Some(elements)
        }
        _ => None,
    }
}

/// End a closed heading-crossing inline copy with `target` trailing breaks.
/// A copy whose run already ends with the block-edge breaks is left alone
/// (`aw2-span-close-inside`).
fn top_up_closed_copy_breaks(element: &mut Element<'_>, target: usize) {
    let Some(elements) = wrapper_elements_mut(element) else {
        return;
    };
    if let Some(first) = elements.first_mut()
        && element_wrapper_tag(first).is_some()
    {
        top_up_closed_copy_breaks(first, target);
        return;
    }
    let mut breaks = 0usize;
    for element in elements.iter().rev() {
        match element {
            Element::LineBreak => breaks += 1,
            Element::LineBreaks(count) => breaks += count.get() as usize,
            Element::Text(text) if text.trim().is_empty() => {}
            _ => break,
        }
    }
    for _ in breaks..target {
        elements.push(Element::LineBreak);
    }
}

fn is_wikidot_embed_no_match_error_block(element: &Element<'_>) -> bool {
    let Element::Container(container) = element else {
        return false;
    };
    container.ctype() == ContainerType::Div
        && container
            .attributes()
            .get()
            .get("class")
            .is_some_and(|class| class.as_ref() == "error-block")
        && matches!(
            container.elements(),
            [Element::Text(text)]
                if text.as_ref() == "Sorry, no match for the embedded content."
        )
}

fn unknown_module_error_block_name<'t>(element: &Element<'t>) -> Option<Cow<'t, str>> {
    match element {
        Element::Module(module) => match module.as_ref() {
            Module::Runtime { name, .. }
                if !Module::is_wikidot_standard_runtime_name(name) =>
            {
                Some(name.clone())
            }
            _ => None,
        },
        Element::Container(container)
            if container.ctype() == ContainerType::Div
                && container
                    .attributes()
                    .get()
                    .get("class")
                    .is_some_and(|class| class.as_ref() == "error-block") =>
        {
            let [
                Element::Text(prefix),
                Element::Container(em),
                Element::Text(mid),
                Element::Link { link, .. },
                Element::Text(suffix),
            ] = container.elements()
            else {
                return None;
            };
            let LinkLocation::Url(url) = link.as_ref() else {
                return None;
            };
            if prefix.as_ref() != "[[module "
                || em.ctype() != ContainerType::Italics
                || mid.as_ref() != "]] No such module, please "
                || url.as_ref() != "https://www.wikidot.com/doc:modules"
                || suffix.as_ref() != " and fix this page."
            {
                return None;
            }
            match em.elements() {
                [Element::Text(name)] => Some(name.clone()),
                _ => None,
            }
        }
        _ => None,
    }
}

fn wikidot_code_is_highlighted(language: Option<&str>) -> bool {
    matches!(language, Some("css" | "python" | "java"))
}

fn attach_wikidot_block_label_spans<'t>(
    element: &mut Element<'t>,
    active: &mut ActiveScopes<'t>,
    trim_next_break: &mut bool,
) {
    if !active.has_active_scope() {
        return;
    }
    let label_spans = active.wikidot_label_spans();
    let has_size = active
        .iter_active_rev()
        .any(|scope| scope.kind == ScopeKind::Size);
    match element {
        Element::Code(code_block) => {
            if let Some(outermost) = label_spans.first() {
                code_block.wikidot_label_spans = vec![outermost.clone()];
            }
            if has_size && wikidot_code_is_highlighted(code_block.language.as_deref()) {
                active.retire_size_scopes();
            }
        }
        Element::Math(math) => {
            if let Some(outermost) = label_spans.first() {
                math.wikidot_label_spans = vec![outermost.clone()];
            }
            if has_size {
                active.retire_size_scopes();
                *trim_next_break = true;
            }
        }
        Element::TableOfContents {
            align,
            wikidot_label_spans,
            ..
        } => {
            if align.is_some()
                && let Some(outermost) = label_spans.first()
            {
                **wikidot_label_spans = vec![outermost.clone()];
            }
            if has_size {
                active.retire_size_scopes();
                *trim_next_break = true;
            }
        }
        Element::TabView(items) => {
            if label_spans.is_empty() {
                return;
            }
            for item in items {
                let (TabViewItem::Tab(tab) | TabViewItem::Remote(tab)) = item else {
                    continue;
                };
                tab.wikidot_label_spans = label_spans.clone();
            }
        }
        _ => {}
    }
}

fn flush_close_run<'t>(
    output: &mut Vec<Element<'t>>,
    run: &mut Vec<Element<'t>>,
    active: &mut ActiveScopes<'t>,
    last_run_outer_scope: &mut RunMergeState,
    run_has_content: &mut bool,
) {
    if !*run_has_content && !run.is_empty() {
        output.append(run);
        last_run_outer_scope.reset();
    } else {
        flush_run(output, run, active, last_run_outer_scope);
    }
    *run_has_content = false;
}

#[derive(Default)]
struct RunMergeState {
    outer: Option<usize>,
    chain: Vec<usize>,
}

impl RunMergeState {
    fn reset(&mut self) {
        self.outer = None;
        self.chain.clear();
    }
}

fn deep_scope_merge<'t>(
    previous: &mut Element<'t>,
    next: Element<'t>,
    previous_chain: &[usize],
    next_chain: &[usize],
    depth: usize,
) {
    let mut next = next;
    let next_children = mem::take(scope_children_mut(&mut next));
    let previous_children = scope_children_mut(previous);
    let mut first = true;
    for child in next_children {
        let mergeable = first
            && previous_chain.get(depth + 1) == next_chain.get(depth + 1)
            && previous_chain.get(depth + 1).is_some()
            && matches!(
                (previous_children.last(), &child),
                (Some(last), child) if same_scope_wrapper(last, child)
            );
        if mergeable {
            let last = previous_children.last_mut().expect("merge checked above");
            deep_scope_merge(last, child, previous_chain, next_chain, depth + 1);
        } else {
            previous_children.push(child);
        }
        first = false;
    }
}

/// Find the materialised container for `wrapper` along the tail chain of
/// `elements` (the last element, descending into last children) and mark it
/// `RETAIN_EMPTY_SPAN`, so trailing-space trims and the empty-inline drop
/// pass keep it. Returns whether such a container was found.
fn retain_tail_scope_container(
    elements: &mut [Element<'_>],
    wrapper: &ScopeWrapper<'_>,
) -> bool {
    let ScopeWrapper::Container { ctype, attributes } = wrapper else {
        return false;
    };
    let Some(last) = elements.last_mut() else {
        return false;
    };
    match last {
        Element::Container(container) => {
            // The deepest match on the tail chain wins, so an identical
            // inner wrapper is marked rather than its parent.
            retain_tail_scope_container(container.elements_mut(), wrapper)
                || (container.ctype() == *ctype
                    && container.attributes() == attributes
                    && {
                        container
                            .set_internal_flag(WikidotInternalFlags::RETAIN_EMPTY_SPAN);
                        true
                    })
        }
        Element::Anchor { elements, .. } => {
            retain_tail_scope_container(elements, wrapper)
        }
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_mut();
            retain_tail_scope_container(elements, wrapper)
        }
        _ => false,
    }
}

fn break_only_identical_scope(element: &Element<'_>, container: &Container<'_>) -> bool {
    match element {
        Element::Container(inner)
            if inner.ctype() == container.ctype()
                && inner.attributes() == container.attributes() =>
        {
            !inner.elements().is_empty()
                && inner
                    .elements()
                    .iter()
                    .all(|child| break_only_identical_scope(child, container))
        }
        _ => matches!(element, Element::LineBreak | Element::LineBreaks(_)),
    }
}

fn flush_run<'t>(
    output: &mut Vec<Element<'t>>,
    run: &mut Vec<Element<'t>>,
    active: &mut ActiveScopes<'t>,
    last_run_outer_scope: &mut RunMergeState,
) {
    if run.is_empty() {
        return;
    }
    let superseded = flush_run_wrapped(output, run, active, last_run_outer_scope);
    for (outer, inner) in superseded {
        active.kill_superseded_scope(outer, inner);
    }
}

fn flush_run_wrapped<'t>(
    output: &mut Vec<Element<'t>>,
    run: &mut Vec<Element<'t>>,
    active: &mut ActiveScopes<'t>,
    last_run_outer_scope: &mut RunMergeState,
) -> Vec<(usize, usize)> {
    let mut superseded = Vec::new();
    let break_total = run.iter().try_fold(0u32, |total, element| match element {
        Element::LineBreak => Some(total + 1),
        Element::LineBreaks(count) => Some(total + count.get()),
        _ => None,
    });
    if let Some(total) = break_total
        && total >= 2
    {
        if let Some(tail) = active.active_tail
            && let ScopeWrapper::Container { ctype, attributes } =
                &active.scopes[tail].wrapper
            && let Some(Element::Container(previous)) = output.last()
            && previous.ctype() == *ctype
            && previous.attributes() == attributes
            && !previous.elements().is_empty()
            && previous
                .elements()
                .iter()
                .all(|element| break_only_identical_scope(element, previous))
        {
            run.clear();
            return superseded;
        }
        let positions = active.active_positions();
        let grouped_breaks = run
            .iter()
            .any(|element| matches!(element, Element::LineBreaks(_)));
        for pair in positions.windows(2) {
            let outer = &active.scopes[pair[0]];
            let inner = &active.scopes[pair[1]];
            if !grouped_breaks
                && outer.kind == inner.kind
                && matches!(outer.kind, ScopeKind::Span | ScopeKind::Size)
                && outer.scored == inner.scored
                && matches!(
                    (&outer.wrapper, &inner.wrapper),
                    (
                        ScopeWrapper::Container {
                            ctype: outer_ctype,
                            attributes: outer_attributes,
                        },
                        ScopeWrapper::Container {
                            ctype: inner_ctype,
                            attributes: inner_attributes,
                        },
                    ) if outer_ctype == inner_ctype
                        && outer_attributes == inner_attributes
                )
            {
                superseded.push((pair[0], pair[1]));
            }
        }
        if output.is_empty() {
            for (outer, inner) in superseded.drain(..) {
                active.kill_superseded_scope(outer, inner);
            }
        }
    }
    if active.wrap_suppression != ScopeWrapSuppression::Inactive {
        let mut wrapped = mem::take(run);
        let ScopeWrapSuppression::BeforeOrdinal(watermark) = active.wrap_suppression
        else {
            unreachable!("non-inactive wrap suppression is BeforeOrdinal");
        };
        let mut position = active.active_tail;
        while let Some(current) = position {
            if current < watermark {
                break;
            }
            let scope = &mut active.scopes[current];
            wrapped = vec![scope.wrapper.wrap(wrapped)];
            scope.content.has_content = true;
            scope.lifecycle.state = ScopeMaterialization::Materialized;
            scope.lifecycle.ever_materialized = true;
            position = scope.previous_active;
        }
        output.extend(wrapped);
        last_run_outer_scope.reset();
        return superseded;
    }
    let outer_scope = active.outer_active_position();
    let chain = active.active_positions();
    let mut wrapped = mem::take(run);
    for scope in active.iter_active_rev() {
        if scope.content.empty_first_child && !scope.content.has_content {
            wrapped.insert(0, Element::Partial(PartialElement::WikidotEmptyInlineOwner));
        }
        wrapped = vec![scope.wrapper.wrap(wrapped)];
    }
    active.mark_active_content();
    if outer_scope.is_some() && wrapped.len() == 1 {
        if outer_scope == last_run_outer_scope.outer
            && run_merges_across_separator(output, &wrapped[0])
        {
            let Some(Element::Text(separator)) = output.pop() else {
                unreachable!("separator space checked above");
            };
            let next = wrapped.pop().expect("wrapped scope element");
            let previous = output
                .last_mut()
                .expect("merge-compatible element checked above");
            scope_children_mut(previous).push(Element::Text(separator));
            let previous_chain = mem::take(&mut last_run_outer_scope.chain);
            deep_scope_merge(previous, next, &previous_chain, &chain, 0);
            last_run_outer_scope.outer = outer_scope;
            last_run_outer_scope.chain = chain;
            return superseded;
        }
        let next = wrapped.pop().expect("wrapped scope element");
        let can_merge = outer_scope == last_run_outer_scope.outer
            && matches!(
                (output.last(), &next),
                (Some(previous), next) if same_scope_wrapper(previous, next)
            );
        if can_merge {
            let previous = output.last_mut().expect("merge checked above");
            let previous_chain = mem::take(&mut last_run_outer_scope.chain);
            deep_scope_merge(previous, next, &previous_chain, &chain, 0);
            last_run_outer_scope.outer = outer_scope;
            last_run_outer_scope.chain = chain;
            return superseded;
        }
        output.push(next);
        last_run_outer_scope.outer = outer_scope;
        last_run_outer_scope.chain = chain;
        return superseded;
    }
    output.extend(wrapped);
    last_run_outer_scope.reset();
    superseded
}

fn element_has_real_content(element: &Element<'_>) -> bool {
    match element {
        Element::Text(text) => !text.trim().is_empty(),
        Element::Container(container) => {
            container.elements().iter().any(element_has_real_content)
        }
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            elements.iter().any(element_has_real_content)
        }
        Element::Anchor { elements, .. } => elements.iter().any(element_has_real_content),
        Element::Partial(_) => false,
        _ => true,
    }
}

fn element_has_visible_size_content(element: &Element<'_>) -> bool {
    match element {
        Element::Text(text) => !text.trim().is_empty(),
        Element::LineBreak
        | Element::LineBreaks(_)
        | Element::Partial(_)
        | Element::Delayed(_) => false,
        Element::Container(container) => container
            .elements()
            .iter()
            .any(element_has_visible_size_content),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            elements.iter().any(element_has_visible_size_content)
        }
        Element::Anchor { elements, .. } => {
            elements.iter().any(element_has_visible_size_content)
        }
        _ => true,
    }
}

fn trim_trailing_space(elements: &mut Vec<Element<'_>>) {
    let Some(last) = elements.last_mut() else {
        return;
    };
    if let Element::Container(container) = last
        && is_inline_scope_ctype(container.ctype())
    {
        let was_empty_mono = container.elements().is_empty()
            && container.ctype() == ContainerType::Monospace
            && container
                .attributes()
                .get()
                .contains_key(WIKIDOT_WS_MONO_VANISH_MARKER);
        trim_trailing_space(container.elements_mut());
        if container.elements().is_empty()
            && !((container.ctype() == ContainerType::Span
                && container.attributes().get().contains_key("id"))
                || (matches!(
                    container.ctype(),
                    ContainerType::Span | ContainerType::Size
                ) && container
                    .has_internal_flag(WikidotInternalFlags::RETAIN_EMPTY_SPAN)))
        {
            elements.pop();
            if was_empty_mono && let Some(previous) = elements.last_mut() {
                strip_vanish_run_tail(previous);
            }
        }
        return;
    }
    if let Element::Color(color) = last {
        let ColorElement {
            elements: inner, ..
        } = color.as_mut();
        let was_empty = inner.is_empty();
        trim_trailing_space(inner);
        if inner.is_empty() {
            elements.pop();
            if was_empty && let Some(previous) = elements.last_mut() {
                strip_vanish_run_tail(previous);
            }
        }
        return;
    }
    if let Element::Anchor {
        elements: inner, ..
    } = last
    {
        trim_trailing_space(inner);
        return;
    }
    if matches!(last, Element::Text(text) if text == " ") {
        elements.pop();
    }
}

pub(crate) fn trim_one_trailing_text_space(elements: &mut Vec<Element<'_>>) {
    let Some(Element::Text(text)) = elements.last_mut() else {
        return;
    };
    if text.ends_with(' ') {
        text.to_mut().pop();
        if text.is_empty() {
            elements.pop();
        }
    }
}

fn sequence_starts_with_repeated_list_marker(
    output: &[Element<'_>],
    run: &[Element<'_>],
) -> bool {
    output
        .iter()
        .chain(run)
        .next()
        .is_some_and(|element| {
            matches!(element, Element::Text(text) if matches!(text.as_ref(), "**" | "##"))
        })
}

fn sequence_ends_with_space(output: &[Element<'_>], run: &[Element<'_>]) -> bool {
    run.last().or_else(|| output.last()).is_some_and(
        |element| matches!(element, Element::Text(text) if text.ends_with(' ')),
    )
}

fn hoist_span_leading_space<'t>(
    at_start: bool,
    output: &mut Vec<Element<'t>>,
    run: &mut Vec<Element<'t>>,
    active: &mut ActiveScopes<'t>,
    last_run_outer_scope: &mut RunMergeState,
) {
    if at_start || elements_end_with_space(output) {
        return;
    }
    if !active.has_active_scope()
        || active
            .active_tail
            .is_some_and(|position| active.scope_has_content(position))
    {
        run.push(text!(" "));
        flush_run(output, run, active, last_run_outer_scope);
        return;
    }
    let positions = active.active_positions();
    let deepest_with_content = positions
        .iter()
        .rposition(|&position| active.scope_has_content(position));
    match deepest_with_content {
        None => {
            output.push(text!(" "));
            last_run_outer_scope.reset();
        }
        Some(last_index) => {
            let prefix = &positions[..=last_index];
            let mut wrapped = vec![text!(" ")];
            for &position in prefix.iter().rev() {
                wrapped = vec![active.scopes[position].wrapper.wrap(wrapped)];
            }
            let next = wrapped.pop().expect("wrapped hoisted space");
            let outer_scope = prefix.first().copied();
            let can_merge = outer_scope == last_run_outer_scope.outer
                && matches!(
                    output.last(),
                    Some(previous) if same_scope_wrapper(previous, &next)
                );
            if can_merge {
                let previous = output.last_mut().expect("merge checked above");
                let previous_chain = mem::take(&mut last_run_outer_scope.chain);
                deep_scope_merge(previous, next, &previous_chain, prefix, 0);
                last_run_outer_scope.outer = outer_scope;
                last_run_outer_scope.chain = prefix.to_vec();
            } else {
                output.push(next);
                last_run_outer_scope.outer = outer_scope;
                last_run_outer_scope.chain = prefix.to_vec();
            }
        }
    }
}

fn span_leading_space_hoists(
    at_start: bool,
    active: &ActiveScopes<'_>,
    output: &[Element<'_>],
) -> bool {
    !at_start
        && !elements_end_with_space(output)
        && (!active.has_active_scope()
            || active
                .active_tail
                .is_some_and(|position| active.scope_has_content(position)))
}

fn elements_end_with_space(elements: &[Element<'_>]) -> bool {
    match elements.last() {
        Some(Element::Text(text)) => text.ends_with(' '),
        Some(Element::Container(container)) => {
            elements_end_with_space(container.elements())
        }
        _ => false,
    }
}

fn align_head_joins_previous_chunk(
    output: &[Element<'_>],
    element: &Element<'_>,
    active: &ActiveScopes<'_>,
) -> bool {
    if !matches!(
        element,
        Element::Container(container)
            if matches!(container.ctype(), ContainerType::Align(_))
    ) {
        return false;
    }
    let Some(position) = active.anchor_position() else {
        return false;
    };
    if !active.scope_is_pending(position) {
        return false;
    }
    let Some(Element::Container(paragraph)) = output.last() else {
        return false;
    };
    if paragraph.ctype() != ContainerType::Paragraph {
        return false;
    }
    let Some(Element::Anchor { elements, .. }) = paragraph.elements().last() else {
        return false;
    };
    matches!(elements.as_slice(), [Element::LineBreak])
}

fn is_vanished_empty_div(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Container(container)
            if container.ctype() == ContainerType::Div
                && container.attributes().is_effectively_empty()
                && container.elements().is_empty()
    ) || matches!(
        element,
        Element::WikidotBlockFrame(frame)
            if frame.collapsible_link.is_none()
                && frame.attributes.is_effectively_empty()
                && frame.children.is_empty()
    )
}

fn is_empty_paragraph(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Container(container)
            if container.ctype() == ContainerType::Paragraph
                && container.elements().is_empty()
                && !container.attributes().get().contains_key("style")
                && !container
                    .attributes()
                    .get()
                    .contains_key(WIKIDOT_CENTERED_DIV_CLOSE_PARAGRAPH_MARKER)
                && !container
                    .attributes()
                    .get()
                    .contains_key(WIKIDOT_CENTERED_RUN_PARAGRAPH_MARKER)
                && !container
                    .attributes()
                    .get()
                    .contains_key(WIKIDOT_CONTROL_ONLY_PARAGRAPH_MARKER)
    )
}

/// A span/inline container whose only visible content is line breaks (a scope
/// segment carrying a boundary break). Live swallows these at block/paragraph
/// boundaries in crossed-scope lowering (align-div-in-item defect 2 / 62b).
fn is_break_only_span(element: &Element<'_>) -> bool {
    let Element::Container(container) = element else {
        return false;
    };
    if !matches!(container.ctype(), ContainerType::Span) {
        return false;
    }
    let els = container.elements();
    !els.is_empty()
        && els
            .iter()
            .all(|el| matches!(el, Element::LineBreak | Element::LineBreaks(_)))
}

fn is_break_only_inline_tree(element: &Element<'_>) -> bool {
    match element {
        Element::LineBreak | Element::LineBreaks(_) => true,
        Element::Container(c)
            if matches!(c.ctype(), ContainerType::Span | ContainerType::Size) =>
        {
            !c.elements().is_empty() && c.elements().iter().all(is_break_only_inline_tree)
        }
        _ => false,
    }
}

/// A span/size scope crossing a tabview whose panel holds a heading or
/// math block is retired by that block: live keeps the scope on the tab
/// label and heading/math label, drops it for everything after the
/// tabview, and leaves one bare break after the tabview script
/// (opus-med-1 cc/size/tab, cc/span/tab). Lowering instead materialises
/// the retired scope as a break-only segment at the panel head before a
/// heading and loses the trailing break, so move that segment out: drop
/// the panel-head segment and leave the bare break after the tabview.
fn repair_tabview_scope_trail(elements: &mut Vec<Element<'_>>, allow_trail: bool) {
    for element in elements.iter_mut() {
        // Inside a frame element (div, collapsible, note, align,
        // blockquote) live leaves the bare break after the frame closes,
        // not after the tabview, so only the panel-head segment removal
        // applies there; the trail insertion is for root, list-item and
        // table-cell sequences.
        let child_allow_trail = allow_trail
            && (matches!(
                element,
                Element::List { .. } | Element::Table(_) | Element::TabView(_)
            ) || matches!(
                element,
                Element::Container(container)
                    if container.ctype() == ContainerType::Paragraph
            ));
        visit_children_mut(element, &mut |children| {
            repair_tabview_scope_trail(children, child_allow_trail);
        });
    }
    let mut idx = 0;
    while idx < elements.len() {
        let needs_trail = match &mut elements[idx] {
            Element::TabView(items) => {
                let crossed = items.iter().any(|item| {
                    matches!(
                        item,
                        TabViewItem::Tab(tab) | TabViewItem::Remote(tab)
                            if !tab.wikidot_label_spans.is_empty()
                    )
                });
                if crossed {
                    for item in items.iter_mut() {
                        let panel = item.elements_mut();
                        let head_segment = panel.len() >= 2
                            && matches!(
                                &panel[0],
                                Element::Container(container)
                                    if matches!(
                                        container.ctype(),
                                        ContainerType::Span | ContainerType::Size
                                    )
                            )
                            && is_break_only_inline_tree(&panel[0])
                            && matches!(
                                &panel[1],
                                Element::Container(container)
                                    if matches!(
                                        container.ctype(),
                                        ContainerType::Header(_)
                                    )
                            );
                        if head_segment {
                            panel.remove(0);
                        }
                    }
                }
                crossed
            }
            _ => false,
        } && subtree_contains_block_math_or_heading(&elements[idx]);
        if needs_trail
            && allow_trail
            && !matches!(
                elements.get(idx + 1),
                Some(Element::LineBreak | Element::LineBreaks(_))
            )
            && !elements.get(idx + 1).is_some_and(is_break_only_inline_tree)
        {
            elements.insert(idx + 1, Element::LineBreak);
            idx += 1;
        }
        idx += 1;
    }
}

fn contains_inline_scope_control(element: &Element<'_>) -> bool {
    if matches!(
        element,
        Element::Partial(
            PartialElement::InlineSizeOpen(..)
                | PartialElement::InlineSizeClose(_)
                | PartialElement::InlineSpanOpen(..)
                | PartialElement::InlineSpanClose(_)
                | PartialElement::InlineFormatOpen(_)
                | PartialElement::InlineFormatClose(_)
                | PartialElement::InlineColorOpen(..)
                | PartialElement::InlineColorClose
                | PartialElement::InlineAnchorOpen(..)
                | PartialElement::InlineAnchorClose(_)
        )
    ) {
        return true;
    }
    let mut contains = false;
    visit_children(element, &mut |children| {
        contains |= children.iter().any(contains_inline_scope_control);
    });
    contains
}

fn inline_scope_controls_are_self_contained(element: &Element<'_>) -> bool {
    fn visit(element: &Element<'_>, counts: &mut [i32; 11]) -> bool {
        if let Element::Partial(partial) = element
            && let Some((class, is_open)) = partial_scope_class(partial)
        {
            if is_open {
                counts[class] += 1;
            } else if counts[class] == 0 {
                return false;
            } else {
                counts[class] -= 1;
            }
            return true;
        }
        let mut valid = true;
        visit_children(element, &mut |children| {
            for child in children {
                valid &= visit(child, counts);
            }
        });
        valid
    }

    let mut counts = [0; 11];
    visit(element, &mut counts) && counts.iter().all(|count| *count == 0)
}

fn partial_scope_class(partial: &PartialElement<'_>) -> Option<(usize, bool)> {
    match partial {
        PartialElement::InlineSizeOpen(..) => Some((0, true)),
        PartialElement::InlineSizeClose(_) => Some((0, false)),
        PartialElement::InlineSpanOpen(..) => Some((1, true)),
        PartialElement::InlineSpanClose(_) => Some((1, false)),
        PartialElement::InlineFormatOpen(kind) => {
            Some((2 + format_class_index(*kind), true))
        }
        PartialElement::InlineFormatClose(kind) => {
            Some((2 + format_class_index(*kind), false))
        }
        PartialElement::InlineColorOpen(..) => Some((9, true)),
        PartialElement::InlineColorClose => Some((9, false)),
        PartialElement::InlineAnchorOpen(..) => Some((10, true)),
        PartialElement::InlineAnchorClose(_) => Some((10, false)),
        _ => None,
    }
}

fn lower_cell_like<'t>(
    elements: &mut Vec<Element<'t>>,
    valid: &BTreeSet<usize>,
    ordinal: &mut usize,
    active: &mut ActiveScopes<'t>,
    bib: &mut Option<BibliographyLowering<'_, 't>>,
) {
    lower_cell_like_inner(elements, valid, ordinal, active, bib, false);
}

fn lower_cell_like_inner<'t>(
    elements: &mut Vec<Element<'t>>,
    valid: &BTreeSet<usize>,
    ordinal: &mut usize,
    active: &mut ActiveScopes<'t>,
    bib: &mut Option<BibliographyLowering<'_, 't>>,
    preserve_foster_residual_newline: bool,
) {
    let start = *ordinal;
    let mut cell_active = ActiveScopes {
        close_pairs: active.close_pairs.clone(),
        cell_local: true,
        drop_empty_inline_owner_paragraph: true,
        ..Default::default()
    };
    let mut cell_trim = false;
    lower_sequence(
        elements,
        valid,
        ordinal,
        &mut cell_active,
        &mut cell_trim,
        bib,
        LowerSeqFlags {
            root_structural_boundary: false,
            segment: false,
            bare_root: false,
            after_collapsible: false,
            after_table: false,
            after_closed_block: false,
        },
    );
    if preserve_foster_residual_newline {
        strip_trailing_space_from_vec_preserving_residual_newline(elements);
    } else {
        strip_trailing_space_from_vec(elements);
    }
    let end = *ordinal;
    let retire: Vec<usize> = active
        .close_pairs
        .iter()
        .filter(|(close, open)| **open < start && start <= **close && **close < end)
        .filter_map(|(_, open)| active.open_instances.get(open).copied())
        .collect();
    for lineage in retire {
        active.retire_scope_by_lineage(lineage);
    }
}

/// H1-H4: a Wikidot heading whose line carries a dropped block closer. The
/// label is lowered inside an implicit heading wrapper span, the wrapper then
/// goes pending, and the rest of the heading line is rendered bare. Later
/// content re-materialises the pending wrapper until a later paired span closer
/// or the next heading ends it.
fn is_wikidot_reopen_collapsible_frame(element: &Element<'_>) -> bool {
    fn children_have_heading_link(elements: &[Element<'_>]) -> bool {
        elements.iter().any(|child| {
            matches!(
                child,
                Element::WikidotBlockFrame(frame)
                    if frame
                        .collapsible_link
                        .as_ref()
                        .is_some_and(|link| link.heading.is_some())
                        || children_have_heading_link(&frame.children)
            )
        })
    }

    matches!(
        element,
        Element::WikidotBlockFrame(frame)
            if frame
                .attributes
                .get()
                .get("class")
                .is_some_and(|class| class.as_ref() == "collapsible-block")
                && children_have_heading_link(&frame.children)
    )
}

fn lower_wikidot_heading_barrier<'t>(
    container: &mut Container<'t>,
    valid: &BTreeSet<usize>,
    ordinal: &mut usize,
    active: &mut ActiveScopes<'t>,
    trim_next_break: &mut bool,
    segment: bool,
    bib: &mut Option<BibliographyLowering<'_, 't>>,
) {
    let mut elements = mem::take(container.elements_mut());
    let mut label = match elements.first() {
        Some(Element::Container(label_container))
            if label_container.ctype() == ContainerType::HeadingLabel =>
        {
            let Element::Container(mut label_container) = elements.remove(0) else {
                unreachable!("checked above")
            };
            mem::take(label_container.elements_mut())
        }
        _ => Vec::new(),
    };

    let wrapper = active.push_heading_wrapper();
    let previous_wrapper = active.heading.wrapper.replace(wrapper);
    lower_sequence(
        &mut label,
        valid,
        ordinal,
        active,
        trim_next_break,
        bib,
        LowerSeqFlags {
            root_structural_boundary: false,
            segment,
            bare_root: false,
            after_collapsible: false,
            after_table: false,
            after_closed_block: false,
        },
    );
    let next_is_reopen_collapsible = active.heading.next_is_reopen_collapsible;
    active.pend_all();
    for position in active.active_positions() {
        if Some(position) != active.heading.wrapper
            && !(next_is_reopen_collapsible
                && position < wrapper
                && active.scopes[position].kind == ScopeKind::Size)
        {
            active.scopes[position].lifecycle.afterlife = false;
        }
    }
    active.heading.barrier_pended = active
        .active_positions()
        .iter()
        .any(|position| Some(*position) != active.heading.wrapper);
    let outer_wrap_suppression = active.wrap_suppression;
    active.wrap_suppression = if next_is_reopen_collapsible {
        ScopeWrapSuppression::Inactive
    } else {
        ScopeWrapSuppression::BeforeOrdinal(active.scopes.len())
    };
    lower_sequence(
        &mut elements,
        valid,
        ordinal,
        active,
        trim_next_break,
        bib,
        LowerSeqFlags {
            root_structural_boundary: false,
            segment,
            bare_root: false,
            after_collapsible: false,
            after_table: false,
            after_closed_block: false,
        },
    );
    active.wrap_suppression = outer_wrap_suppression;
    let mut kill = Vec::new();
    let next_is_reopen_heading_image = active.heading.next_is_reopen_heading_image;
    for position in active.active_positions() {
        if position != wrapper
            && (active.scopes[position].wrapper.tag() == InlineTag::Span
                || (position > wrapper
                    && active.scopes[position].wrapper.tag() == InlineTag::Anchor))
            && !(next_is_reopen_heading_image && position > wrapper)
            && !(next_is_reopen_collapsible
                && position < wrapper
                && active.scopes[position].kind == ScopeKind::Size)
        {
            kill.push(position);
        }
    }
    let has_surviving_size = next_is_reopen_collapsible
        && active
            .active_positions()
            .into_iter()
            .any(|pos| pos < wrapper && active.scopes[pos].kind == ScopeKind::Size);
    for position in kill {
        active.kill_scope(position);
    }
    if has_surviving_size {
        active.kill_scope(wrapper);
        active.heading.wrapper = previous_wrapper;
    } else {
        active.ensure_scope_in_istack(wrapper);
        active.heading.wrapper = Some(wrapper);
    }

    if let [
        Element::Anchor {
            elements: anchor_children,
            ..
        },
    ] = label.as_mut_slice()
        && matches!(
            anchor_children.as_slice(),
            [Element::Container(span)]
                if span.ctype() == ContainerType::Span
                    && span.attributes().get().is_empty()
                    && span.elements().is_empty()
        )
    {
        anchor_children.clear();
    }
    label.append(&mut elements);
    *container.elements_mut() = label;
}

/// Whether a frame's direct children need the root block pass: only that pass
/// (`lower_root_sequence`) acts on the post-list tail marks; `lower_sequence`
/// strips them without acting, so a marked frame close lost the tail break and
/// kept the scope wrapping the post-list segment (ledger item 60 residual
/// R-frame; saved-page probes `muse-probe-fr60-x-u-*`, `x-bold-*`,
/// `x-ital-*`, `x-strike-*`, `x-u-size/anchor`, `x-u-2tail`, `x-u-note-*`).
fn frame_children_need_root_tail_assembly(
    elements: &[Element<'_>],
    outer_span_size_open: bool,
) -> bool {
    elements.iter().any(is_tail_marked_list)
        // The plain (unmarked) blank-tail routing reassembles the body with
        // the root pass, whose list separator synthesis assumes no enclosing
        // scope: with an outer span/size scope open the legacy frame path
        // stays (its output matches live there).
        || (!outer_span_size_open
            && (frame_has_post_list_blank_tail(elements)
                || frame_has_empty_scored_anchor_before_code(elements)))
}

/// Whether a frame body holds a plain (unmarked) post-list blank tail: an
/// explicit list followed, after a content-bearing pending-safe run, by a
/// paragraph carrying a span/size scope close (sptail
/// `muse-probe-sptail-div-span-blank(-text)`). No tail marks are involved,
/// so the mark check above never fires; the root pass owns the blank-tail
/// accounting the legacy frame path drops. The run-content gate keeps empty
/// tails on the legacy path.
fn frame_has_post_list_blank_tail(children: &[Element<'_>]) -> bool {
    children.iter().enumerate().any(|(index, element)| {
        let Element::Container(paragraph) = element else {
            return false;
        };
        if paragraph.ctype() != ContainerType::Paragraph
            || !paragraph_has_scope_close(paragraph)
        {
            return false;
        }
        children[..index]
            .iter()
            .rposition(|sibling| {
                matches!(
                    sibling,
                    Element::List {
                        wikidot_explicit_block: true,
                        ..
                    }
                )
            })
            .is_some_and(|list| {
                index > list + 1
                    && children[list + 1..index]
                        .iter()
                        .all(|middle| middle.paragraph_safe())
                    && pending_tail_has_content(&children[list + 1..index])
            })
    })
}

/// Sptail: restore the blank line's newline-text the frame paragraph gather
/// drops from a plain post-list tail run. At page root the run keeps the
/// blank's newline as raw text (`[y, Text("\n")]`), which evidences the
/// blank for the root gates; in frame bodies both newlines vanish
/// (`[y]`), so the routed root pass is given the root-identical shape by
/// splicing the remnant back before the closing paragraph. Only unmarked
/// lists are touched: marked tails carry their own evidence, and a run
/// that already ends with newline-text is left alone.
fn materialize_frame_blank_tails(children: &mut Vec<Element<'_>>) {
    let mut splices = Vec::new();
    for (index, element) in children.iter().enumerate() {
        let Element::Container(paragraph) = element else {
            continue;
        };
        if paragraph.ctype() != ContainerType::Paragraph
            || !paragraph_has_scope_close(paragraph)
        {
            continue;
        }
        let Some(list) = children[..index].iter().rposition(|sibling| {
            matches!(
                sibling,
                Element::List {
                    wikidot_explicit_block: true,
                    ..
                }
            )
        }) else {
            continue;
        };
        if index <= list + 1
            || !children[list + 1..index]
                .iter()
                .all(|middle| middle.paragraph_safe())
            || !pending_tail_has_content(&children[list + 1..index])
            || is_tail_marked_list(&children[list])
        {
            continue;
        }
        let trailing_blank = matches!(
            &children[index - 1],
            Element::Text(text) if text.trim().is_empty() && text.contains('\n')
        );
        if !trailing_blank {
            splices.push(index);
        }
    }
    for index in splices.into_iter().rev() {
        children.insert(index, Element::Text(Cow::Borrowed("\n")));
    }
}

/// Frame vehicles whose direct children are block-assembled like page root
/// content on live: div, note, collapsible and blockquote bodies (probed:
/// `muse-probe-fr60-*` for div/note/collapsible, `muse-probe-bqftail-bq-*`
/// for blockquote — a crossed/list-crossing tail with an own-line closer
/// keeps the tail break before the frame close exactly as at page root).
/// Align bodies assemble differently (own residual family) and other
/// contexts (list items, table cells) are unprobed, so they keep the legacy
/// frame lowering.
fn frame_uses_root_tail_assembly(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Collapsible { .. } | Element::WikidotBlockFrame { .. }
    ) || matches!(
        element,
        Element::Container(container)
            if matches!(
                container.ctype(),
                ContainerType::Div | ContainerType::Note | ContainerType::Blockquote
            )
    )
}

fn lower_children<'t>(
    element: &mut Element<'t>,
    valid: &BTreeSet<usize>,
    ordinal: &mut usize,
    active: &mut ActiveScopes<'t>,
    trim_next_break: &mut bool,
    segment: bool,
    bib: &mut Option<BibliographyLowering<'_, 't>>,
) -> bool {
    if let Element::Table(table) = element {
        for row in &mut table.rows {
            for cell in &mut row.cells {
                lower_cell_like(&mut cell.elements, valid, ordinal, active, bib);
            }
        }
        return true;
    }

    if let Element::Partial(PartialElement::WikidotFoster(tail)) = element {
        lower_foster(tail, valid, ordinal, active, bib);
        return true;
    }

    if let Element::Container(container) = element
        && matches!(container.ctype(), ContainerType::Header(_))
    {
        if container
            .attributes()
            .get()
            .contains_key(crate::tree::WIKIDOT_HEADING_REOPEN_MARKER)
        {
            let outer_wrap_suppression = active.wrap_suppression;
            if active.wrap_suppression == ScopeWrapSuppression::Inactive {
                let watermark = if active.heading.in_reopen_heading_image {
                    active
                        .heading
                        .wrapper
                        .map_or(active.scopes.len(), |wrapper| wrapper + 1)
                } else {
                    active.scopes.len()
                };
                active.wrap_suppression = ScopeWrapSuppression::BeforeOrdinal(watermark);
            }
            lower_sequence(
                container.elements_mut(),
                valid,
                ordinal,
                active,
                trim_next_break,
                bib,
                LowerSeqFlags {
                    root_structural_boundary: false,
                    segment,
                    bare_root: false,
                    after_collapsible: false,
                    after_table: false,
                    after_closed_block: false,
                },
            );
            active.wrap_suppression = outer_wrap_suppression;
            return true;
        }
        if container
            .attributes()
            .get()
            .contains_key(crate::tree::WIKIDOT_HEADING_BARRIER_MARKER)
        {
            lower_wikidot_heading_barrier(
                container,
                valid,
                ordinal,
                active,
                trim_next_break,
                segment,
                bib,
            );
            return true;
        }
        if container
            .attributes()
            .get()
            .contains_key(crate::tree::WIKIDOT_HEADING_EMPTIED_MARKER)
            && let Some(wrapper) = active.heading.wrapper.take()
        {
            active.kill_scope(wrapper);
            active.heading.wrapper_dying = false;
        }
        if segment || active.cell_local {
            active.sync_chain_to_istack();
        }
        let scope_crosses_heading = active.has_active_scope();
        let started_in_anchor = active.anchor_position().is_some();
        let entry_positions = active.active_positions();
        let had_elements = !container.elements().is_empty();
        let heading_effects = lower_sequence(
            container.elements_mut(),
            valid,
            ordinal,
            active,
            trim_next_break,
            bib,
            LowerSeqFlags {
                root_structural_boundary: false,
                segment,
                bare_root: false,
                after_collapsible: false,
                after_table: false,
                after_closed_block: false,
            },
        );
        if segment {
            active.pend_all();
            let mut kill = Vec::new();
            let mut opened_inner_anchor = false;
            let mut opened_inner_scored_span = 0usize;
            let mut opened_inner_scored_anchor = 0usize;
            for position in active.active_positions() {
                let scope = &active.scopes[position];
                let opened_inside = !entry_positions.contains(&position);
                if scope.wrapper.tag() == InlineTag::Span {
                    let produced = opened_inside
                        || tree_contains_wrapper(container.elements(), &scope.wrapper);
                    if produced {
                        if opened_inside && scope.scored {
                            opened_inner_scored_span += 1;
                        }
                        kill.push(position);
                    }
                } else if opened_inside && scope.wrapper.tag() == InlineTag::Anchor {
                    if scope.scored {
                        opened_inner_scored_anchor += 1;
                    }
                    kill.push(position);
                    opened_inner_anchor = true;
                }
            }
            for position in kill {
                active.kill_scope(position);
            }
            active.nested_scored_span_closers += opened_inner_scored_span;
            active.nested_scored_anchor_closers += opened_inner_scored_anchor;
            if opened_inner_anchor && !scope_crosses_heading {
                let wrapper = active.push_heading_wrapper();
                if opened_inner_scored_anchor == 0 {
                    active.scopes[wrapper].lifecycle.ever_materialized = true;
                    active.pend_all();
                }
                active.ensure_scope_in_istack(wrapper);
                active.heading.wrapper = Some(wrapper);
            }
        }
        if had_elements && container.elements().is_empty() {
            container.attributes_mut().insert(
                crate::tree::WIKIDOT_HEADING_EMPTIED_MARKER,
                Cow::Borrowed(""),
            );
        }
        if scope_crosses_heading && !container.elements().is_empty() {
            let empty_anchor_only = matches!(
                container.elements(),
                [Element::Anchor { elements, .. }]
                    if elements.iter().all(|item| {
                        matches!(
                            item,
                            Element::Partial(
                                PartialElement::WikidotEmptyInlineOwner
                                    | PartialElement::WikidotEmptyRawSpan
                            )
                        )
                    })
            );
            let scored_anchor_killed_outer = started_in_anchor
                && active.anchor_position().is_none()
                && heading_effects.scored_span_closed_anywhere
                && matches!(
                    container.elements().first(),
                    Some(Element::Anchor { elements, .. })
                        if elements.iter().all(|item| {
                            matches!(
                                item,
                                Element::Partial(PartialElement::WikidotEmptyInlineOwner)
                            )
                        })
                );
            if empty_anchor_only || scored_anchor_killed_outer {
                let Some(Element::Anchor { elements, .. }) =
                    container.elements_mut().first_mut()
                else {
                    unreachable!("heading barrier anchor verified above");
                };
                elements.clear();
                container.attributes_mut().insert(
                    crate::tree::WIKIDOT_HEADING_BARRIER_MARKER,
                    Cow::Borrowed(""),
                );
            } else {
                insert_wikidot_heading_label_span(container.elements_mut());
            }
            *trim_next_break = true;
        }
        return true;
    }

    let eject = matches!(element, Element::Collapsible { .. })
        || matches!(element, Element::WikidotBlockFrame { .. })
        || matches!(
            element,
            Element::Container(container) if matches!(
                container.ctype(),
                ContainerType::Div
                    | ContainerType::Blockquote
                    | ContainerType::Align(_)
            )
        );
    let is_align_frame = matches!(
        element,
        Element::Container(container) if matches!(container.ctype(), ContainerType::Align(_))
    ) || matches!(
        element,
        Element::WikidotBlockFrame(frame)
            if frame
                .attributes
                .get()
                .get("style")
                .is_some_and(|style| style.contains("text-align:"))
    );
    let frame_children = eject
        || matches!(
            element,
            Element::Container(container)
                if container.ctype() == ContainerType::Note
        );
    let mut lowered = false;
    let preserve_frame_entry =
        matches!(element, Element::List { .. } | Element::TabView(_));
    let panel_edge = preserve_frame_entry && matches!(element, Element::TabView(_));
    let truncate_at_entry = matches!(element, Element::List { .. });
    let is_prelist_chunk_frame = matches!(
        element,
        Element::Container(container)
            if matches!(
                container.ctype(),
                ContainerType::Div | ContainerType::Note | ContainerType::Blockquote
            )
    );
    // R-frame (ledger item 60 residual): compute before the visit closure borrows
    // `element`; see the delegation comment inside the closure.
    let root_tail_vehicle = frame_uses_root_tail_assembly(element);
    let top_up_frame_tail = root_tail_vehicle;
    // B2 (item 82 residual): the post-list crossing-anchor-close signal is
    // scoped to the element whose children are being lowered; a nested frame
    // consumes its own, and only the outer_close_eof frame at the end of this
    // function reads it.
    let outer_post_list_close = active.list_crossing.post_list_crossed_close;
    let mut frame_post_list_close = false;
    let is_paragraph = matches!(
        element,
        Element::Container(container) if container.ctype() == ContainerType::Paragraph
    );
    let is_blockquote_container = matches!(
        element,
        Element::Container(container) if container.ctype() == ContainerType::Blockquote
    );
    let outer_drop_empty_inline_owner_paragraph =
        active.drop_empty_inline_owner_paragraph;
    let next_drop_empty_inline_owner_paragraph = match element {
        Element::Collapsible { .. }
        | Element::TabView(_)
        | Element::WikidotBlockFrame { .. } => true,
        Element::Container(container)
            if matches!(
                container.ctype(),
                ContainerType::Div | ContainerType::Blockquote
            ) =>
        {
            true
        }
        _ => outer_drop_empty_inline_owner_paragraph,
    };
    let is_enclosing_block = matches!(element, Element::Collapsible(_))
        || matches!(
            element,
            Element::Container(container) if container.ctype() == ContainerType::Div
        )
        || matches!(
            element,
            Element::WikidotBlockFrame(frame)
                if !frame
                    .attributes
                    .get()
                    .get("style")
                    .is_some_and(|style| style.contains("text-align:"))
        );
    if is_enclosing_block {
        active.enclosing_block_depth += 1;
    }
    let had_span_or_size_scope = active.has_span_or_size_scope();
    let has_scored_span_scope = active.has_scored_span_scope();
    let mut retained_empty_children = Vec::new();
    let mut allocation_children = Vec::new();
    let explicit_list_children = matches!(
        element,
        Element::List {
            wikidot_explicit_block: true,
            ..
        }
    );
    let mut visit = |children: &mut Vec<Element<'t>>| {
        lowered = true;
        let outer_explicit_item_depth = active.explicit_item_depth;
        let outer_explicit_item_entry_scopes =
            std::mem::take(&mut active.explicit_item_entry_scopes);
        if explicit_list_children {
            active.explicit_item_depth = outer_explicit_item_depth + 1;
            active.explicit_item_entry_scopes = active.active_positions();
        } else {
            active.explicit_item_depth = 0;
        }
        active.list_crossing.post_list_crossed_close = false;
        if truncate_at_entry {
            active.sync_chain_to_istack();
        }
        // Frame-content lowering (d8-44): record which span/size scopes
        // entered from outside, so tabview-adjacent segments inside this
        // frame keep the entering scope's segment live renders. Non-frame
        // children clear the snapshot (tab bodies, list items, ...).
        let outer_entry = active.frame_entry.take();
        if frame_children {
            active.frame_entry = Some(active.active_positions());
        } else if preserve_frame_entry && outer_entry.is_some() {
            active.frame_entry = outer_entry.clone();
        }
        // R-frame (ledger item 60 residual) + R-bq-frame-br: a
        // div/note/collapsible/blockquote body whose explicit list carries a
        // post-list inline-scope tail mark is assembled by the root block
        // pass, which owns that tail accounting (scope retirement + tail
        // break). Without this the frame close lost the tail break and kept
        // the enclosing scope wrapped around the post-list segment (live:
        // `<span>b</span><br></div>`, `<span>b</span><br></blockquote>`).
        // The heading-barrier pended-copy flag is per-sequence: a nested
        // sequence (an item body) must not inherit the outer one, and only a
        // list item's own sequence reads it back (aw-anchor-close-on-heading).
        let barrier_pended_outer = active.heading.barrier_pended;
        active.heading.barrier_pended = false;
        let mut saw_empty_inline_owner = false;
        let pre_lowering_allocation =
            sequence_is_spaced_empty_inline_allocation(children);
        active.drop_empty_inline_owner_paragraph = next_drop_empty_inline_owner_paragraph;
        let outer_in_blockquote_children = active.in_blockquote_children;
        active.in_blockquote_children = is_blockquote_container;
        if root_tail_vehicle
            && frame_children_need_root_tail_assembly(
                children,
                active.has_span_or_size_scope(),
            )
        {
            materialize_frame_blank_tails(children);
            lower_root_sequence(children, valid, ordinal, active, trim_next_break, bib);
        } else {
            let had_scored_anchor_block_wrap =
                frame_children && prepare_frame_scored_anchor_block_wrap(children);
            let effects = lower_sequence(
                children,
                valid,
                ordinal,
                active,
                trim_next_break,
                bib,
                LowerSeqFlags {
                    root_structural_boundary: false,
                    segment,
                    bare_root: false,
                    after_collapsible: false,
                    after_table: false,
                    after_closed_block: false,
                },
            );
            saw_empty_inline_owner = effects.saw_empty_inline_owner;
            if had_scored_anchor_block_wrap {
                finalize_frame_scored_anchor_block_wrap(children);
            }
            if is_paragraph && effects.scored_span_closed_anywhere {
                strip_trailing_run_before_newline_tail(children);
            }
            if truncate_at_entry {
                lift_size_breaks_before_list_heading(children);
            }
        }
        let retain = if is_paragraph {
            saw_empty_inline_owner
                && children.is_empty()
                && !outer_drop_empty_inline_owner_paragraph
        } else {
            (saw_empty_inline_owner
                && !children.is_empty()
                && all_whitespace_text(children))
                || (pre_lowering_allocation && all_whitespace_text(children))
        };
        retained_empty_children.push(retain);
        allocation_children.push(pre_lowering_allocation);
        if is_blockquote_container
            && outer_in_blockquote_children
            && let Some(position) = active.anchor_position()
        {
            let scored_nested_bq_drop = active.scope_is_scored(position)
                && matches!(
                    children.last(),
                    Some(Element::Container(inner_bq))
                        if inner_bq.ctype() == ContainerType::Blockquote
                            && matches!(
                                inner_bq.elements().last(),
                                Some(Element::Anchor { elements, .. })
                                    if !elements.is_empty()
                            )
                );
            let unscored_trailing_break_drop = !active.scope_is_scored(position)
                && matches!(
                    children.last(),
                    Some(Element::Container(p))
                        if p.ctype() == ContainerType::Paragraph
                            && matches!(
                                p.elements().last(),
                                Some(Element::Anchor { elements, .. })
                                    if matches!(elements.last(), Some(Element::LineBreak))
                            )
                );
            if scored_nested_bq_drop || unscored_trailing_break_drop {
                children.append(&mut active.copies_from(position));
            }
        }
        if is_blockquote_container
            && !outer_in_blockquote_children
            && children.len() >= 2
            && matches!(
                &children[0],
                Element::Container(p)
                    if p.ctype() == ContainerType::Paragraph
                        && p.attributes().get().is_empty()
                        && matches!(
                            p.elements().last(),
                            Some(Element::Anchor { elements, .. })
                                if elements.iter().all(|item| {
                                    matches!(
                                        item,
                                        Element::Partial(
                                            PartialElement::WikidotEmptyInlineOwner
                                                | PartialElement::WikidotEmptyRawSpan
                                        )
                                    )
                                })
                        )
            )
            && matches!(
                &children[1],
                Element::Container(inner_bq)
                    if inner_bq.ctype() == ContainerType::Blockquote
                        && inner_bq.elements().len() >= 2
                        && matches!(
                            inner_bq.elements().first(),
                            Some(Element::Anchor { elements, .. })
                                if elements.iter().all(|item| {
                                    matches!(
                                        item,
                                        Element::Partial(
                                            PartialElement::WikidotEmptyInlineOwner
                                                | PartialElement::WikidotEmptyRawSpan
                                        )
                                    )
                                })
                        )
            )
        {
            let Element::Container(inner_bq) = &mut children[1] else {
                unreachable!();
            };
            inner_bq.elements_mut().remove(0);
            let Element::Container(mut p) = children.remove(0) else {
                unreachable!();
            };
            let mut unwrapped = std::mem::take(p.elements_mut());
            unwrapped.append(children);
            *children = unwrapped;
        }
        active.in_blockquote_children = outer_in_blockquote_children;
        let barrier_pended_here =
            mem::replace(&mut active.heading.barrier_pended, barrier_pended_outer);
        if truncate_at_entry && barrier_pended_here {
            emit_item_end_reopened_copy(children, active);
        }
        if segment {
            active.pend_all();
        }
        // A heading that ends a frame already consumed its own newline.
        // Leaving the trim set eats the newline after the frame close.
        // d4-46 (b): same when the heading ends the frame through a trailing
        // list (live keeps both tail breaks after the close).
        if eject && *trim_next_break {
            let ends_with_heading =
                matches!(
                    children.last(),
                    Some(Element::Container(container))
                        if matches!(container.ctype(), ContainerType::Header(_))
                ) || matches!(children.last(), Some(Element::List { .. }));
            if ends_with_heading {
                *trim_next_break = false;
            }
        }
        // A module that ends a block frame (align/div/note/collapsible/blockquote)
        // already consumed its own trailing newline inside the frame; leaving
        // `trim_next_break` set leaks out and drops the `<br />` after `</div>`.
        if (frame_children || panel_edge)
            && *trim_next_break
            && matches!(
                children.last(),
                Some(Element::Module(_) | Element::Style(_))
            )
        {
            *trim_next_break = false;
        }
        if eject {
            eject_segment_trailing_space(children);
            strip_trailing_space_from_vec(children);
        }
        // Item 60 frame-context: inside a [[div]], [[note]], or blockquote
        // frame, a segmentation-produced pre-list chunk keeps the enclosing
        // scope's first paragraph (merging into it, or taking a fresh `<p>`
        // when it is the frame's head chunk) instead of re-materializing the
        // scope as a sibling. Blockquote rows were the R-bq residual of
        // PR #1297; saved-page probes (muse-probe-bq60-*) show the same
        // paragraph placement inside a quote body. Other eject frames
        // (align/collapsible) are unprobed and stay ungated.
        if is_prelist_chunk_frame {
            merge_frame_prelist_chunks(children);
        }
        // Trailing frame-edge segment (d8-44): emitted after the eject
        // passes above, which would eat a trailing space-only segment.
        // A tab panel is not a frame; a preserved outer frame entry counts
        // the same there (probes muse-probe-f8g3793-span-min3 and
        // muse-probe-f8g3793-div-nested-tabview).
        let panel_edge = panel_edge && active.frame_entry.is_some();
        if (frame_children || panel_edge)
            && matches!(children.last(), Some(Element::TabView(_)))
            && let Some(wrapper) = tabview_frame_wrapper(active)
        {
            children.extend(wrap_scope_elements(&[wrapper], vec![text!(" ")]));
        }
        if top_up_frame_tail {
            top_up_crossing_anchor_color_breaks(children);
        }
        if is_align_frame
            && active.has_unscored_span_or_size_scope()
            && matches!(
                children.as_slice(),
                [.., prev, Element::Container(tail)]
                    if (matches!(
                        prev,
                        Element::Container(c) if matches!(c.ctype(), ContainerType::Align(_))
                    ) || matches!(
                        prev,
                        Element::WikidotBlockFrame(frame)
                            if frame
                                .attributes
                                .get()
                                .get("style")
                                .is_some_and(|style| style.contains("text-align:"))
                    ))
                        && matches!(
                            tail.ctype(),
                            ContainerType::Span | ContainerType::Size
                        )
                        && sequence_has_inline_content(tail.elements())
            )
            && !loose_tail_ends_with_whitespace_or_break(children)
        {
            append_breaks_to_loose_tail(children, 2);
        }
        frame_post_list_close = active.list_crossing.post_list_crossed_close;
        active.list_crossing.post_list_crossed_close = outer_post_list_close;
        active.frame_entry = outer_entry;
        active.drop_empty_inline_owner_paragraph =
            outer_drop_empty_inline_owner_paragraph;
        active.explicit_item_depth = outer_explicit_item_depth;
        active.explicit_item_entry_scopes = outer_explicit_item_entry_scopes;
    };
    if let Element::List {
        wikidot_explicit_block: true,
        items,
        ..
    } = element
    {
        split_scored_span_blank_line_list_items(items, has_scored_span_scope, false);
    }
    visit_children_mut(element, &mut visit);
    if had_span_or_size_scope
        && let Element::List {
            wikidot_explicit_block: true,
            items,
            ..
        } = element
    {
        trim_explicit_list_middle_paragraph_span_breaks(items);
    }
    if had_span_or_size_scope
        && let Element::List {
            wikidot_explicit_block: false,
            items,
            ..
        } = element
    {
        trim_wikitext_list_scope_breaks_before_nested_list(items);
    }
    if is_enclosing_block {
        active.enclosing_block_depth -= 1;
        active.mark_crossed_enclosing_block();
    }
    if let Element::Container(container) = element
        && container.ctype() == ContainerType::Paragraph
        && retained_empty_children.first().copied().unwrap_or(false)
    {
        container.elements_mut().clear();
        container
            .attributes_mut()
            .insert(WIKIDOT_CONTROL_ONLY_PARAGRAPH_MARKER, Cow::Borrowed(""));
    } else if let Element::Container(container) = element
        && container.ctype() == ContainerType::Div
        && allocation_children.first().copied().unwrap_or(false)
        && all_whitespace_text(container.elements())
    {
        // A div whose body was a spaced empty-inline allocation keeps
        // nothing of it: live drops the separator remnant (REFCORR351
        // i09).
        container.elements_mut().clear();
    } else if let Element::Container(container) = element
        && allocation_children.first().copied().unwrap_or(false)
        && matches!(
            container.ctype(),
            ContainerType::Bold
                | ContainerType::Italics
                | ContainerType::Underline
                | ContainerType::Superscript
                | ContainerType::Subscript
                | ContainerType::Strikethrough
                | ContainerType::Monospace
        )
    {
        // A format container whose body was a spaced empty-inline
        // allocation survives empty in live (REFCORR351 l11); mark it
        // like a control-only format so the empty-scope drop keeps it.
        container
            .attributes_mut()
            .insert("data-ftml-retain-control-format", Cow::Borrowed(""));
    } else if let Element::List { items, .. } = element {
        let mut flags = retained_empty_children.into_iter();
        mark_retained_empty_list_items(items, &mut flags);
    }
    // Item 84(c): `unfolded_tail_start` is computed by the table cut on the
    // pre-lowering body (`keep_wikidot_row_suffix`), but frame assembly and
    // inline-scope lowering rewrite the body — a straddling scope wraps the
    // suffix run (and elements before the cut may merge) so the stored
    // index lands inside the scope tail and the tail renders inside the
    // content div instead of outside it (live hoists the tail out of
    // `collapsible-block-content` but keeps it inside the unfolded wrapper).
    // Re-derive the split from the lowered children.
    if let Element::Collapsible(collapsible) = element
        && collapsible.unfolded_tail_start.is_some()
        && let Some(split) = lowered_row_suffix_split(&collapsible.elements)
    {
        collapsible.unfolded_tail_start = Some(split);
    }
    if let Element::WikidotBlockFrame(frame) = element
        && frame.outer_close_eof
    {
        fix_outer_close_eof_breaks(&mut frame.children, frame_post_list_close);
    }
    lowered
}

fn subtree_contains_row_suffix(element: &Element<'_>) -> bool {
    let mut found = matches!(element, Element::Text(text) if text.as_ref() == "||");
    if !found {
        visit_children(element, &mut |children| {
            if !found {
                for child in children {
                    if subtree_contains_row_suffix(child) {
                        found = true;
                        break;
                    }
                }
            }
        });
    }
    found
}

fn lowered_row_suffix_split(elements: &[Element<'_>]) -> Option<usize> {
    let table_pos = elements
        .iter()
        .rposition(|element| matches!(element, Element::Table(_)))?;
    (table_pos + 1..elements.len())
        .find(|&index| subtree_contains_row_suffix(&elements[index]))
}

fn is_scope_wrapper_element(element: &Element<'_>) -> bool {
    match element {
        Element::Container(container) => is_inline_scope_ctype(container.ctype()),
        Element::Color { .. } | Element::Anchor { .. } => true,
        _ => false,
    }
}

fn tree_contains_wrapper(elements: &[Element<'_>], wrapper: &ScopeWrapper<'_>) -> bool {
    let probe = wrapper.wrap(Vec::new());
    for element in elements {
        if same_scope_wrapper(element, &probe) {
            return true;
        }
        if let Some(children) = subtree_children(element)
            && tree_contains_wrapper(children, wrapper)
        {
            return true;
        }
    }
    false
}

fn insert_wikidot_heading_label_span(elements: &mut Vec<Element<'_>>) {
    if elements.len() == 1 && is_scope_wrapper_element(&elements[0]) {
        insert_wikidot_heading_label_span(scope_children_mut(&mut elements[0]));
        return;
    }
    let label = mem::take(elements);
    elements.push(Element::Container(Box::new(Container::new(
        ContainerType::HeadingLabel,
        label,
        AttributeMap::new(),
    ))));
}

pub(crate) fn visit_children<'t>(
    element: &Element<'t>,
    visit: &mut dyn FnMut(&[Element<'t>]),
) {
    match element {
        Element::Container(container) => visit(container.elements()),
        Element::Table(table) => {
            for row in &table.rows {
                for cell in &row.cells {
                    visit(&cell.elements);
                }
            }
        }
        Element::TabView(tabs) => {
            for item in tabs {
                visit(item.elements());
            }
        }
        Element::Anchor { elements, .. } => visit(elements),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            visit(elements)
        }
        Element::Collapsible(collapsible) => visit(&collapsible.elements),
        Element::Include(include) => visit(&include.elements),
        Element::WikidotBlockFrame(frame) => visit(&frame.children),
        Element::List { items, .. } => {
            for item in items.iter() {
                match item {
                    ListItem::Elements { elements, .. } => visit(elements),
                    ListItem::SubList { element } => visit_children(element, visit),
                }
            }
        }
        Element::DefinitionList(items) => {
            for item in items {
                visit(&item.key_elements);
                visit(&item.value_elements);
            }
        }
        Element::Partial(partial) => match partial {
            PartialElement::ListItem(ListItem::Elements { elements, .. }) => {
                visit(elements)
            }
            PartialElement::ListItem(ListItem::SubList { element }) => {
                visit_children(element, visit)
            }
            PartialElement::TableRow(row) => {
                for cell in &row.cells {
                    visit(&cell.elements);
                }
            }
            PartialElement::TableCell(cell) => visit(&cell.elements),
            PartialElement::WikidotFoster(elements) => visit(elements),
            PartialElement::WikidotCollapsibleTail(elements) => visit(elements),
            PartialElement::WikidotCollapsibleHeadingEnd => {}
            PartialElement::Tab(tab) => visit(&tab.elements),
            PartialElement::RubyText(ruby_text) => visit(&ruby_text.elements),
            PartialElement::WikidotEmptyInlineOwner
            | PartialElement::WikidotEmptyRawSpan
            | PartialElement::WikidotBlockOpen(_)
            | PartialElement::WikidotBlockClose(_)
            | PartialElement::InlineSizeOpen(..)
            | PartialElement::InlineSizeClose(_)
            | PartialElement::InlineSpanOpen(..)
            | PartialElement::InlineSpanClose(_)
            | PartialElement::InlineFormatOpen(_)
            | PartialElement::InlineFormatClose(_)
            | PartialElement::InlineColorOpen(..)
            | PartialElement::InlineColorClose
            | PartialElement::InlineAnchorOpen(..)
            | PartialElement::InlineAnchorClose(_)
            | PartialElement::WikidotEquationNumber(..) => {}
        },
        _ => {}
    }
}

#[inline]
pub(crate) fn has_visitable_children(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Container(_)
            | Element::Table(_)
            | Element::TabView(_)
            | Element::Anchor { .. }
            | Element::Collapsible { .. }
            | Element::Color { .. }
            | Element::Include { .. }
            | Element::WikidotBlockFrame { .. }
            | Element::List { .. }
            | Element::DefinitionList(_)
            | Element::Partial(_)
    )
}

#[inline]
pub(crate) fn visit_children_mut<'t>(
    element: &mut Element<'t>,
    visit: &mut dyn FnMut(&mut Vec<Element<'t>>),
) {
    if has_visitable_children(element) {
        visit_children_mut_inner(element, visit);
    }
}

fn visit_children_mut_inner<'t>(
    element: &mut Element<'t>,
    visit: &mut dyn FnMut(&mut Vec<Element<'t>>),
) {
    match element {
        Element::Container(container) => visit(container.elements_mut()),
        Element::Table(table) => {
            for row in &mut table.rows {
                for cell in &mut row.cells {
                    visit(&mut cell.elements);
                }
            }
        }
        Element::TabView(tabs) => {
            for item in tabs {
                visit(item.elements_mut());
            }
        }
        Element::Anchor { elements, .. } => visit(elements),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_mut();
            visit(elements)
        }
        Element::Collapsible(collapsible) => visit(&mut collapsible.elements),
        Element::Include(include) => visit(&mut include.elements),
        Element::WikidotBlockFrame(frame) => visit(&mut frame.children),
        Element::List { items, .. } => {
            for item in items.iter_mut() {
                match item {
                    ListItem::Elements { elements, .. } => visit(elements),
                    ListItem::SubList { element } => visit_children_mut(element, visit),
                }
            }
        }
        Element::DefinitionList(items) => {
            for item in items {
                visit(&mut item.key_elements);
                visit(&mut item.value_elements);
            }
        }
        Element::Partial(partial) => match partial {
            PartialElement::ListItem(ListItem::Elements { elements, .. }) => {
                visit(elements)
            }
            PartialElement::ListItem(ListItem::SubList { element }) => {
                visit_children_mut(element, visit)
            }
            PartialElement::TableRow(row) => {
                for cell in &mut row.cells {
                    visit(&mut cell.elements);
                }
            }
            PartialElement::TableCell(cell) => visit(&mut cell.elements),
            PartialElement::WikidotFoster(elements) => visit(elements),
            PartialElement::WikidotCollapsibleTail(elements) => visit(elements),
            PartialElement::WikidotCollapsibleHeadingEnd => {}
            PartialElement::Tab(tab) => visit(&mut tab.elements),
            PartialElement::RubyText(ruby_text) => visit(&mut ruby_text.elements),
            PartialElement::WikidotEmptyInlineOwner
            | PartialElement::WikidotEmptyRawSpan
            | PartialElement::WikidotBlockOpen(_)
            | PartialElement::WikidotBlockClose(_)
            | PartialElement::InlineSizeOpen(..)
            | PartialElement::InlineSizeClose(_)
            | PartialElement::InlineSpanOpen(..)
            | PartialElement::InlineSpanClose(_)
            | PartialElement::InlineFormatOpen(_)
            | PartialElement::InlineFormatClose(_)
            | PartialElement::InlineColorOpen(..)
            | PartialElement::InlineColorClose
            | PartialElement::InlineAnchorOpen(..)
            | PartialElement::InlineAnchorClose(_)
            | PartialElement::WikidotEquationNumber(..) => {}
        },
        _ => {}
    }
}

fn split_scored_span_blank_line_list_items<'t>(
    items: &mut [ListItem<'t>],
    outer_scored_span: bool,
    nested: bool,
) {
    for item in items.iter_mut() {
        match item {
            ListItem::Elements {
                attributes,
                elements,
            } => {
                if attributes
                    .get()
                    .contains_key(WIKIDOT_LIST_ITEM_BLANK_LINE_MARKER)
                    && !elements.iter().any(|element| {
                        matches!(
                            element,
                            Element::Container(container)
                                if container.ctype() == ContainerType::Paragraph
                        )
                    })
                    && let Some(pos) = elements
                        .iter()
                        .position(|element| matches!(element, Element::LineBreak))
                    && pos > 0
                {
                    let mut inner_span_stack: Vec<bool> = Vec::new();
                    for element in &elements[..pos] {
                        match element {
                            Element::Partial(PartialElement::InlineSpanOpen(
                                attrs,
                                ..,
                            )) => {
                                inner_span_stack.push(
                                    attrs.get().contains_key("data-ftml-score-span"),
                                );
                            }
                            Element::Partial(PartialElement::InlineSpanClose(_)) => {
                                inner_span_stack.pop();
                            }
                            _ => {}
                        }
                    }
                    let has_prefix_content = elements[..pos].iter().any(|el| {
                        !matches!(
                            el,
                            Element::Partial(PartialElement::InlineSpanOpen(..))
                                | Element::Partial(PartialElement::InlineSpanClose(_))
                        )
                    });
                    let mut final_span_depth: usize = 0;
                    for element in elements.iter() {
                        match element {
                            Element::Partial(PartialElement::InlineSpanOpen(..)) => {
                                final_span_depth += 1;
                            }
                            Element::Partial(PartialElement::InlineSpanClose(_)) => {
                                final_span_depth = final_span_depth.saturating_sub(1);
                            }
                            _ => {}
                        }
                    }
                    let active_scored = if !has_prefix_content {
                        None
                    } else if let Some(&inner) = inner_span_stack.last() {
                        (outer_scored_span || final_span_depth > 0).then_some(inner)
                    } else {
                        outer_scored_span.then_some(true)
                    };
                    let already_double_break =
                        matches!(elements.get(pos + 1), Some(Element::LineBreak));
                    let tail_start = if already_double_break {
                        pos + 2
                    } else {
                        pos + 1
                    };
                    if let Some(is_scored) = active_scored
                        && tail_start < elements.len()
                    {
                        let later_breaks: Vec<usize> = elements[tail_start..]
                            .iter()
                            .enumerate()
                            .filter_map(|(i, el)| {
                                matches!(el, Element::LineBreak).then_some(tail_start + i)
                            })
                            .collect();
                        if !outer_scored_span
                            && final_span_depth > 0
                            && !later_breaks.is_empty()
                        {
                            let rest = elements.split_off(tail_start);
                            if !already_double_break {
                                elements.push(Element::LineBreak);
                            }
                            let mut segments: Vec<Vec<Element<'t>>> = Vec::new();
                            let mut current: Vec<Element<'t>> = Vec::new();
                            for el in rest {
                                if matches!(el, Element::LineBreak) {
                                    if !current.is_empty() {
                                        segments.push(std::mem::take(&mut current));
                                    }
                                } else {
                                    current.push(el);
                                }
                            }
                            if !current.is_empty() {
                                segments.push(current);
                            }
                            let seg_count = segments.len();
                            for (idx, seg) in segments.into_iter().enumerate() {
                                if idx + 1 < seg_count {
                                    elements.push(Element::Container(Box::new(
                                        Container::new(
                                            ContainerType::Paragraph,
                                            seg,
                                            AttributeMap::new(),
                                        ),
                                    )));
                                } else {
                                    elements.extend(seg);
                                }
                            }
                        } else {
                            let has_loose_tail =
                                elements[tail_start..].windows(2).any(|w| {
                                    matches!(w, [Element::Text(_), Element::Text(_)])
                                });
                            if outer_scored_span && !nested && later_breaks.len() >= 2 {
                                let rest = elements.split_off(tail_start);
                                if !already_double_break {
                                    elements.push(Element::LineBreak);
                                }
                                let mut segments: Vec<Vec<Element<'t>>> = Vec::new();
                                let mut current: Vec<Element<'t>> = Vec::new();
                                let mut kept_first_break = false;
                                for el in rest {
                                    if matches!(el, Element::LineBreak) {
                                        if !kept_first_break {
                                            kept_first_break = true;
                                            current.push(el);
                                        } else if !current.is_empty() {
                                            segments.push(std::mem::take(&mut current));
                                        }
                                    } else {
                                        current.push(el);
                                    }
                                }
                                if !current.is_empty() {
                                    segments.push(current);
                                }
                                let seg_count = segments.len();
                                for (idx, seg) in segments.into_iter().enumerate() {
                                    if idx + 1 < seg_count {
                                        elements.push(Element::Container(Box::new(
                                            Container::new(
                                                ContainerType::Paragraph,
                                                seg,
                                                AttributeMap::new(),
                                            ),
                                        )));
                                    } else {
                                        elements.extend(seg);
                                    }
                                }
                            } else if !is_scored || nested || has_loose_tail {
                                let tail = elements.split_off(tail_start);
                                if !already_double_break {
                                    elements.push(Element::LineBreak);
                                }
                                elements.push(Element::Container(Box::new(
                                    Container::new(
                                        ContainerType::Paragraph,
                                        tail,
                                        AttributeMap::new(),
                                    ),
                                )));
                            } else if !already_double_break {
                                elements.insert(pos + 1, Element::LineBreak);
                            }
                        }
                    }
                }
                if attributes
                    .get()
                    .contains_key(WIKIDOT_LIST_ITEM_BLANK_LINE_MARKER)
                    && let Some(Element::Container(last_para)) = elements.last_mut()
                    && last_para.ctype() == ContainerType::Paragraph
                {
                    let para_elems = last_para.elements_mut();
                    let mut span_depth: usize = 0;
                    let mut last_break_in_span: Option<usize> = None;
                    for (idx, el) in para_elems.iter().enumerate() {
                        match el {
                            Element::Partial(PartialElement::InlineSpanOpen(..)) => {
                                span_depth += 1;
                            }
                            Element::Partial(PartialElement::InlineSpanClose(_)) => {
                                span_depth = span_depth.saturating_sub(1);
                            }
                            Element::LineBreak if span_depth > 0 => {
                                last_break_in_span = Some(idx);
                            }
                            _ => {}
                        }
                    }
                    if span_depth > 0
                        && let Some(brk) = last_break_in_span
                        && brk + 1 < para_elems.len()
                    {
                        let mut tail = para_elems.split_off(brk);
                        tail.remove(0); // drop the separating LineBreak
                        elements.extend(tail);
                    }
                }
                for child in elements.iter_mut() {
                    if let Element::List { items, .. } = child {
                        split_scored_span_blank_line_list_items(
                            items,
                            outer_scored_span,
                            true,
                        );
                    }
                }
            }
            ListItem::SubList { element } => {
                if let Element::List { items, .. } = element.as_mut() {
                    split_scored_span_blank_line_list_items(
                        items,
                        outer_scored_span,
                        true,
                    );
                }
            }
        }
    }
}

fn lift_size_breaks_before_list_heading(elements: &mut [Element<'_>]) {
    for index in 1..elements.len().saturating_sub(1) {
        let (prefix, suffix) = elements.split_at_mut(index);
        let [Element::Container(paragraph), heading, ..] = suffix else {
            continue;
        };
        if paragraph.ctype() == ContainerType::Paragraph
            && paragraph.attributes().is_effectively_empty()
            && matches!(
                prefix.last(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            )
            && let [size @ Element::Container(container)] = paragraph.elements()
            && container.ctype() == ContainerType::Size
            && container
                .elements()
                .iter()
                .try_fold(0, |total, element| {
                    super::wikidot_break_count(element).map(|count| total + count)
                })
                .is_some_and(|count| count >= 2)
            && let Element::Container(heading) = heading
            && matches!(heading.ctype(), ContainerType::Header(_))
            && heading
                .elements()
                .first()
                .is_some_and(|label| same_scope_wrapper(size, label))
        {
            suffix[0] = paragraph.elements_mut().remove(0);
        }
    }
}

fn trim_explicit_list_middle_paragraph_span_breaks<'t>(items: &mut [ListItem<'t>]) {
    for item in items.iter_mut() {
        match item {
            ListItem::Elements { elements, .. } => {
                for idx in 0..elements.len().saturating_sub(1) {
                    let next_is_paragraph = matches!(
                        &elements[idx + 1],
                        Element::Container(container)
                            if container.ctype() == ContainerType::Paragraph
                    );
                    if !next_is_paragraph {
                        continue;
                    }
                    if let Element::Container(paragraph) = &mut elements[idx]
                        && paragraph.ctype() == ContainerType::Paragraph
                        && let Some(Element::Container(span)) =
                            paragraph.elements_mut().last_mut()
                        && span.ctype() == ContainerType::Span
                    {
                        while matches!(
                            span.elements().last(),
                            Some(Element::LineBreak | Element::LineBreaks(_))
                        ) {
                            span.elements_mut().pop();
                        }
                    }
                }
                for child in elements.iter_mut() {
                    if let Element::List { items, .. } = child {
                        trim_explicit_list_middle_paragraph_span_breaks(items);
                    }
                }
            }
            ListItem::SubList { element } => {
                if let Element::List { items, .. } = element.as_mut() {
                    trim_explicit_list_middle_paragraph_span_breaks(items);
                }
            }
        }
    }
}

/// In a wikitext (non-explicit) list item, a span/size container that is
/// immediately followed by a nested list loses its trailing line breaks:
/// live drops the breaks at the seam where the item's inline run meets the
/// nested list, exactly as it does for the unscoped item, instead of
/// wrapping them into the span (opus-med-1 wf-sizespan ulnest/olul family).
/// Whether every element is a line break or whitespace-only text, with at
/// least one break present: the shape of a span/size segment that only
/// carries the newlines around a block it surrounds.
fn is_break_only_segment(elements: &[Element<'_>]) -> bool {
    let mut breaks = 0usize;
    for element in elements {
        match element {
            Element::LineBreak => breaks += 1,
            Element::LineBreaks(count) => breaks += count.get() as usize,
            Element::Text(text) if text.trim().is_empty() => {}
            _ => return false,
        }
    }
    breaks > 0
}

fn span_or_size_elements<'a, 't>(element: &'a Element<'t>) -> Option<&'a [Element<'t>]> {
    match element {
        Element::Container(container)
            if matches!(container.ctype(), ContainerType::Span | ContainerType::Size) =>
        {
            Some(container.elements())
        }
        _ => None,
    }
}

/// A span/size scope holding only a module/style placeholder is not
/// paragraph content in live output: the bare scope sits around the
/// module token between paragraphs (census c/cp/cl size|span/css).
/// Unwrap a paragraph holding only such a scope (plus breaks), and
/// split such a scope out of a paragraph edge it shares with text.
/// Runs in the seam repair and again late, after later passes may have
/// re-wrapped the lone scope in a paragraph.
pub(crate) fn split_module_scope_paragraphs(elements: &mut Vec<Element<'_>>) {
    for element in elements.iter_mut() {
        if matches!(
            element,
            Element::Container(container) if container.ctype() == ContainerType::Paragraph
        ) {
            continue;
        }
        visit_children_mut(element, &mut |children| {
            split_module_scope_paragraphs(children);
        });
    }
    // A span/size scope holding only a module/style placeholder is not
    // paragraph content in live output: the bare scope sits around the
    // module token between paragraphs (census c/cp/cl size|span/css).
    // Unwrap a paragraph holding only such a scope (plus breaks), and
    // split such a scope out of a paragraph edge it shares with text.
    fn lone_module_scope(element: &Element<'_>) -> bool {
        match element {
            Element::Module(_) | Element::Style(_) => true,
            Element::Container(container)
                if matches!(
                    container.ctype(),
                    ContainerType::Span | ContainerType::Size
                ) =>
            {
                container.elements().iter().any(|child| {
                    matches!(child, Element::Module(_) | Element::Style(_))
                        || lone_module_scope(child)
                }) && container.elements().iter().all(|child| {
                    lone_module_scope(child)
                        || matches!(child, Element::LineBreak | Element::LineBreaks(_))
                        || matches!(child, Element::Text(text) if text.trim().is_empty())
                        || matches!(
                            child,
                            Element::Partial(
                                PartialElement::WikidotEmptyInlineOwner
                                    | PartialElement::WikidotEmptyRawSpan
                            )
                        )
                })
            }
            _ => false,
        }
    }
    fn is_break_or_space(element: &Element<'_>) -> bool {
        matches!(element, Element::LineBreak | Element::LineBreaks(_))
            || matches!(element, Element::Text(text) if text.trim().is_empty())
    }
    let mut index = 0;
    while index < elements.len() {
        let action = match &elements[index] {
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph =>
            {
                let children = container.elements();
                let scopes: Vec<usize> = children
                    .iter()
                    .enumerate()
                    .filter(|(_, child)| {
                        lone_module_scope(child) && matches!(child, Element::Container(_))
                    })
                    .map(|(pos, _)| pos)
                    .collect();
                if scopes.len() == 1
                    && children
                        .iter()
                        .enumerate()
                        .all(|(pos, child)| pos == scopes[0] || is_break_or_space(child))
                {
                    Some(0)
                } else if children.len() > 2
                    && lone_module_scope(children.last().expect("non-empty"))
                    && matches!(children.last(), Some(Element::Container(_)))
                    && matches!(
                        children.get(children.len() - 2),
                        Some(Element::LineBreak | Element::LineBreaks(_))
                    )
                {
                    Some(1)
                } else if children.len() > 2
                    && lone_module_scope(&children[0])
                    && matches!(children[0], Element::Container(_))
                    && matches!(
                        children.get(1),
                        Some(Element::LineBreak | Element::LineBreaks(_))
                    )
                {
                    Some(2)
                } else if children.len() >= 2
                    && lone_module_scope(children.last().expect("non-empty"))
                    && matches!(children.last(), Some(Element::Container(_)))
                {
                    Some(3)
                } else {
                    None
                }
            }
            _ => None,
        };
        match action {
            Some(0) => {
                let scope = if let Element::Container(container) = &mut elements[index] {
                    let mut inner = std::mem::take(container.elements_mut());
                    inner
                        .drain(..)
                        .find(|child| lone_module_scope(child))
                        .expect("lone module scope checked")
                } else {
                    unreachable!()
                };
                elements[index] = scope;
                index += 1;
            }
            Some(1) => {
                let scope = if let Element::Container(container) = &mut elements[index] {
                    let scope = container
                        .elements_mut()
                        .pop()
                        .expect("trailing module scope checked");
                    container.elements_mut().pop();
                    scope
                } else {
                    unreachable!()
                };
                elements.insert(index + 1, scope);
                index += 2;
            }
            Some(2) => {
                let scope = if let Element::Container(container) = &mut elements[index] {
                    let scope = container.elements_mut().remove(0);
                    container.elements_mut().remove(0);
                    scope
                } else {
                    unreachable!()
                };
                elements.insert(index, scope);
                index += 2;
            }
            Some(3) => {
                let scope = if let Element::Container(container) = &mut elements[index] {
                    let children = container.elements_mut();
                    let scope = children.pop().expect("trailing module scope checked");
                    while let Some(Element::Text(text)) = children.last_mut() {
                        let trimmed_len = text.trim_end_matches([' ', '\t']).len();
                        if trimmed_len == 0 {
                            children.pop();
                        } else {
                            if trimmed_len < text.len() {
                                *text = Cow::Owned(text[..trimmed_len].to_owned());
                            }
                            break;
                        }
                    }
                    scope
                } else {
                    unreachable!()
                };
                elements.insert(index + 1, scope);
                index += 2;
            }
            _ => index += 1,
        }
    }
    fn has_visible_inline_content(element: &Element<'_>) -> bool {
        match element {
            Element::LineBreak | Element::LineBreaks(_) => false,
            Element::Text(text) => !text.trim().is_empty(),
            Element::Partial(
                PartialElement::WikidotEmptyInlineOwner
                | PartialElement::WikidotEmptyRawSpan,
            ) => false,
            Element::Container(container)
                if matches!(
                    container.ctype(),
                    ContainerType::Span | ContainerType::Size
                ) =>
            {
                container.elements().iter().any(has_visible_inline_content)
            }
            _ => true,
        }
    }
    let mut index = 0;
    while index + 1 < elements.len() {
        if lone_module_scope(&elements[index])
            && matches!(&elements[index], Element::Container(_))
        {
            let mut run_end = index + 1;
            while run_end < elements.len()
                && elements[run_end].paragraph_safe()
                && !lone_module_scope(&elements[run_end])
                && !matches!(elements[run_end], Element::Footnote(_))
            {
                run_end += 1;
            }
            if run_end > index + 1
                && elements[index + 1..run_end]
                    .iter()
                    .any(has_visible_inline_content)
            {
                let mut run: Vec<Element<'_>> =
                    elements.drain(index + 1..run_end).collect();
                while let Some(Element::Text(text)) = run.first_mut() {
                    let trimmed = text.trim_start_matches([' ', '\t']);
                    if trimmed.is_empty() {
                        run.remove(0);
                    } else {
                        if trimmed.len() < text.len() {
                            *text = Cow::Owned(trimmed.to_owned());
                        }
                        break;
                    }
                }
                elements.insert(
                    index + 1,
                    Element::Container(Box::new(Container::new(
                        ContainerType::Paragraph,
                        run,
                        AttributeMap::new(),
                    ))),
                );
                index += 2;
                continue;
            }
        }
        index += 1;
    }
}

/// Post-lowering seam repairs for span/size scopes crossing block
/// boundaries (opus-med-1 wf-sizespan family), mirroring how live treats
/// the scope at each seam:
/// - a heading label wrapped by nested span/size scopes keeps only the
///   outermost scope;
/// - a break-only span/size segment immediately before a heading
///   inside a table cell is dropped (at root the segment survives
///   folded into a paragraph, inside an align block it stays bare);
/// - a break-only span/size segment immediately after a definition list
///   or a table of contents is dropped;
/// - after a code block the crossed scopes' break-only segments go bare,
///   except that a plain (unhighlighted) block keeps its outermost
///   segment wrapped.
fn repair_wikidot_scope_block_seams(elements: &mut Vec<Element<'_>>) {
    repair_scope_seams_in_vec(elements);
}

/// Inside a table cell, a break-only span/size segment immediately
/// before a heading is dropped entirely: live emits the heading as the
/// cell's first node, while at root the same segment survives folded
/// into a paragraph and inside an align block it stays bare
/// (opus-med-1 wf-sizespan cell family).
fn drop_break_segment_before_heading(elements: &mut Vec<Element<'_>>) {
    let mut idx = 0;
    while idx + 1 < elements.len() {
        let drop_segment = span_or_size_elements(&elements[idx])
            .is_some_and(is_break_only_segment)
            && matches!(
                &elements[idx + 1],
                Element::Container(container)
                    if matches!(container.ctype(), ContainerType::Header(_))
            );
        if drop_segment {
            elements.remove(idx);
        } else {
            idx += 1;
        }
    }
}

fn repair_scope_seams_in_vec(elements: &mut Vec<Element<'_>>) {
    split_module_scope_paragraphs(elements);
    for element in elements.iter_mut() {
        if let Element::Container(container) = element
            && matches!(container.ctype(), ContainerType::Header(_))
        {
            collapse_heading_scope_chain(container.elements_mut());
        }
        if let Element::Table(table) = element {
            for row in &mut table.rows {
                for cell in &mut row.cells {
                    drop_break_segment_before_heading(&mut cell.elements);
                }
            }
        }
        visit_children_mut(element, &mut |children| {
            repair_scope_seams_in_vec(children);
        });
    }
    let mut idx = 0;
    while idx + 1 < elements.len() {
        // After a code block, live unwraps the break-only segments of the
        // scopes it crossed: for a highlighted block every segment goes
        // bare; for a plain block the outermost segment stays wrapped and
        // only the inner ones go bare.
        let code_highlighted = match &elements[idx] {
            Element::Code(code_block) => {
                Some(wikidot_code_is_highlighted(code_block.language.as_deref()))
            }
            _ => None,
        };
        if let Some(highlighted) = code_highlighted {
            let mut j = idx + 1;
            let mut first = true;
            while j < elements.len()
                && span_or_size_elements(&elements[j]).is_some_and(is_break_only_segment)
            {
                if highlighted || !first {
                    let Element::Container(container) = &mut elements[j] else {
                        unreachable!()
                    };
                    let breaks = std::mem::take(container.elements_mut());
                    elements.remove(j);
                    let count = breaks.len();
                    for (offset, br) in breaks.into_iter().enumerate() {
                        elements.insert(j + offset, br);
                    }
                    j += count;
                } else {
                    j += 1;
                }
                first = false;
            }
        }
        let drop_segment = matches!(
            elements[idx],
            Element::DefinitionList(_) | Element::TableOfContents { .. }
        ) && span_or_size_elements(&elements[idx + 1])
            .is_some_and(is_break_only_segment);
        if drop_segment {
            elements.remove(idx + 1);
            continue;
        }
        idx += 1;
    }
}

/// Unwrap nested span/size containers in a heading's label chain, keeping
/// only the outermost: live applies a single scope to a heading label no
/// matter how many span/size scopes surround the heading. The chain must
/// end in the heading-label container: scopes authored inside the heading
/// line form a similar chain ending in bare text, and live keeps every
/// authored level there.
fn collapse_heading_scope_chain(children: &mut [Element<'_>]) {
    fn chain_ends_in_heading_label(elements: &[Element<'_>]) -> bool {
        match elements {
            [Element::Container(container)]
                if matches!(
                    container.ctype(),
                    ContainerType::Span | ContainerType::Size
                ) =>
            {
                chain_ends_in_heading_label(container.elements())
            }
            [Element::Container(container)] => {
                container.ctype() == ContainerType::HeadingLabel
            }
            _ => false,
        }
    }

    let [Element::Container(outer)] = &mut children[..] else {
        return;
    };
    if !matches!(outer.ctype(), ContainerType::Span | ContainerType::Size) {
        return;
    }
    if !chain_ends_in_heading_label(outer.elements()) {
        // A heading whose whole label is one format run inside crossing
        // span/size scopes lowers as scope > format > label; live keeps
        // only the outermost scope, outside the label span, with the
        // format inside it (cn/scp-foundation-und-kis shape).
        fn format_label_chain(elements: &[Element<'_>]) -> Option<Vec<ContainerType>> {
            match elements {
                [Element::Container(container)]
                    if matches!(
                        container.ctype(),
                        ContainerType::Span | ContainerType::Size
                    ) =>
                {
                    format_label_chain(container.elements())
                }
                [Element::Container(container)]
                    if matches!(
                        container.ctype(),
                        ContainerType::Bold
                            | ContainerType::Italics
                            | ContainerType::Underline
                            | ContainerType::Superscript
                            | ContainerType::Subscript
                            | ContainerType::Strikethrough
                            | ContainerType::Monospace
                    ) =>
                {
                    let mut rest = format_label_chain(container.elements())?;
                    rest.insert(0, container.ctype());
                    Some(rest)
                }
                [Element::Container(container)]
                    if container.ctype() == ContainerType::HeadingLabel =>
                {
                    Some(Vec::new())
                }
                _ => None,
            }
        }
        let Some(formats) = format_label_chain(outer.elements()) else {
            return;
        };
        if formats.is_empty() {
            unreachable!();
        }
        // Detach the label content from the innermost end of the chain.
        fn take_label_content<'x>(elements: &mut [Element<'x>]) -> Vec<Element<'x>> {
            let [Element::Container(container)] = &mut elements[..] else {
                unreachable!()
            };
            if container.ctype() == ContainerType::HeadingLabel {
                return std::mem::take(container.elements_mut());
            }
            take_label_content(container.elements_mut())
        }
        let content = take_label_content(outer.elements_mut());
        let mut inner = content;
        for ctype in formats.iter().rev() {
            inner = vec![Element::Container(Box::new(Container::new(
                *ctype,
                inner,
                AttributeMap::new(),
            )))];
        }
        *outer.elements_mut() = vec![Element::Container(Box::new(Container::new(
            ContainerType::HeadingLabel,
            inner,
            AttributeMap::new(),
        )))];
        return;
    }
    loop {
        let [Element::Container(outer)] = &mut children[..] else {
            return;
        };
        let inner = outer.elements_mut();
        let [Element::Container(inner_container)] = &mut inner[..] else {
            return;
        };
        if !matches!(
            inner_container.ctype(),
            ContainerType::Span | ContainerType::Size
        ) {
            return;
        }
        let innermost = std::mem::take(inner_container.elements_mut());
        *inner = innermost;
    }
}

fn trim_wikitext_list_scope_breaks_before_nested_list<'t>(items: &mut [ListItem<'t>]) {
    for item in items.iter_mut() {
        let ListItem::Elements { elements, .. } = item else {
            continue;
        };
        for idx in 0..elements.len().saturating_sub(1) {
            if !matches!(elements[idx + 1], Element::List { .. }) {
                continue;
            }
            if let Element::Container(container) = &mut elements[idx]
                && matches!(container.ctype(), ContainerType::Span | ContainerType::Size)
            {
                let children = container.elements_mut();
                while matches!(
                    children.last(),
                    Some(Element::LineBreak | Element::LineBreaks(_))
                ) {
                    children.pop();
                }
            }
        }
    }
}

fn is_wikidot_block_partial(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Partial(
            PartialElement::WikidotBlockOpen(_) | PartialElement::WikidotBlockClose(_)
        )
    )
}

fn wikidot_frame_attributes<'a>(pairs: &[(&'a str, &'a str)]) -> AttributeMap<'a> {
    let mut attributes = AttributeMap::new();
    for (key, value) in pairs {
        attributes.insert(key, Cow::Borrowed(value));
    }
    attributes
}

struct WikidotFrameBuild<'t> {
    head: usize,
    attributes: AttributeMap<'t>,
    children: Vec<Element<'t>>,
    scored_div: bool,
    link: Option<WikidotFrameLink<'t>>,
    outer_close_eof: bool,
}

struct WikidotHeadingFrame<'t> {
    attributes: AttributeMap<'t>,
    children: Vec<Element<'t>>,
}

struct WikidotReopenState<'t> {
    start_depth: usize,
    head: usize,
    heading: HeadingReopen<'t>,
}

fn reopen_heading_container<'t>(
    elements: Vec<Element<'t>>,
    heading: &HeadingReopen<'t>,
) -> Element<'t> {
    let mut attributes = AttributeMap::new();
    attributes.insert(WIKIDOT_HEADING_REOPEN_MARKER, Cow::Borrowed(""));
    if let Some(id) = &heading.id {
        attributes.insert("id", id.clone());
    }
    Element::Container(Box::new(Container::new(
        ContainerType::Header(Heading {
            level: heading.level,
            has_toc: false,
        }),
        elements,
        attributes,
    )))
}

fn unwrap_scored_frame_edges<'t>(children: &mut Vec<Element<'t>>) {
    if children.is_empty() {
        return;
    }
    // Mirror legacy scored-div normalization (edge paragraphs unwrap, middle
    // ones stay); the flat path already carries real breaks, so no newline
    // separators are added.
    let unwrap_at = |children: &mut Vec<Element<'t>>, index: usize| {
        // A lone-break paragraph is a raw-line pair (@@@@ / @@@@), which
        // live renders as <p><br></p>: keep it wrapped, since the frame's
        // trailing-break pop would eat the exposed break.
        let is_paragraph = matches!(
            children.get(index),
            Some(Element::Container(container))
                if container.ctype() == ContainerType::Paragraph
                    && !matches!(container.elements(), [Element::LineBreak])
        );
        if is_paragraph {
            let inner = match &mut children[index] {
                Element::Container(container) => mem::take(container.elements_mut()),
                _ => unreachable!("checked above"),
            };
            children.splice(index..=index, inner);
        }
    };
    let last = children.len() - 1;
    unwrap_at(children, last);
    if last > 0 {
        unwrap_at(children, 0);
    }
}

struct WikidotCollapsibleClose<'t> {
    show_bottom: bool,
    hide_text: Option<Cow<'t, str>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FrameAssemblyConfig {
    at_root: bool,
    row_suffix: bool,
    preserve_close_heads: BTreeSet<usize>,
}

struct WikidotFrameAssembly<'t> {
    output: Vec<Element<'t>>,
    stack: Vec<WikidotFrameBuild<'t>>,
    collapsible_closes: BTreeMap<usize, WikidotCollapsibleClose<'t>>,
    note_opens: BTreeSet<usize>,
    heading_frame: Option<WikidotHeadingFrame<'t>>,
    reopen: Option<WikidotReopenState<'t>>,
    forced_collapsible_closes: BTreeSet<usize>,
    omit_close_heads: BTreeSet<usize>,
    swallow_next_orphan_break: bool,
    orphan_scored_div_space: bool,
    config: FrameAssemblyConfig,
}

impl<'t> WikidotFrameAssembly<'t> {
    fn new(at_root: bool, row_suffix: bool) -> Self {
        WikidotFrameAssembly {
            output: Vec::new(),
            stack: Vec::new(),
            collapsible_closes: BTreeMap::new(),
            note_opens: BTreeSet::new(),
            heading_frame: None,
            reopen: None,
            forced_collapsible_closes: BTreeSet::new(),
            omit_close_heads: BTreeSet::new(),
            swallow_next_orphan_break: false,
            orphan_scored_div_space: false,
            config: FrameAssemblyConfig {
                at_root,
                row_suffix,
                preserve_close_heads: BTreeSet::new(),
            },
        }
    }

    fn top(&mut self) -> &mut Vec<Element<'t>> {
        if let Some(frame) = &mut self.heading_frame {
            return &mut frame.children;
        }
        match self.stack.last_mut() {
            Some(frame) => &mut frame.children,
            None => &mut self.output,
        }
    }

    fn push(&mut self, element: Element<'t>) {
        if self.swallow_next_orphan_break {
            self.swallow_next_orphan_break = false;
            if matches!(element, Element::LineBreak) {
                return;
            }
        }
        if self.orphan_scored_div_space {
            self.orphan_scored_div_space = false;
            if matches!(&element, Element::Text(text) if text.starts_with("||")) {
                self.top().push(Element::Text(Cow::Borrowed(" ")));
            }
        }
        match element {
            Element::Partial(PartialElement::WikidotBlockOpen(shell)) => {
                self.open_shell(shell);
            }
            Element::Partial(PartialElement::WikidotBlockClose(kind)) => {
                self.close_kind(kind);
            }
            Element::Partial(PartialElement::WikidotCollapsibleTail(tail)) => {
                self.top().extend(*tail);
            }
            Element::Partial(PartialElement::WikidotCollapsibleHeadingEnd) => {
                self.force_close_wikidot_reopen();
            }
            Element::TabView(mut items) => {
                self.push_tabview(&mut items);
            }
            element => {
                self.top().push(element);
            }
        }
    }

    fn force_close_wikidot_reopen(&mut self) {
        let Some(state) = self.reopen.take() else {
            return;
        };
        if let Some(frame) = self.heading_frame.take()
            && (state.heading.id.is_some() || !frame.children.is_empty())
        {
            let element = Element::Container(Box::new(Container::new(
                ContainerType::Header(Heading {
                    level: state.heading.level,
                    has_toc: false,
                }),
                frame.children,
                frame.attributes,
            )));
            match self.stack.last_mut() {
                Some(frame) => frame.children.push(element),
                None => self.output.push(element),
            }
        }
        while self.stack.len() > state.start_depth {
            self.pop_frame(false);
        }
        self.forced_collapsible_closes.insert(state.head);
    }

    fn open_shell(&mut self, shell: WikidotBlockShell<'t>) {
        match shell {
            WikidotBlockShell::Div {
                head,
                attributes,
                scored,
                outer_close_eof,
            } => {
                let head = usize::try_from(head).unwrap_or(usize::MAX);
                self.stack.push(WikidotFrameBuild {
                    head,
                    attributes,
                    children: Vec::new(),
                    scored_div: scored,
                    link: None,
                    outer_close_eof,
                });
            }
            WikidotBlockShell::Note {
                head,
                outer_close_eof,
            } => {
                let head = usize::try_from(head).unwrap_or(usize::MAX);
                self.note_opens.insert(head);
                self.stack.push(WikidotFrameBuild {
                    head,
                    attributes: wikidot_frame_attributes(&[("class", "wiki-note")]),
                    children: Vec::new(),
                    scored_div: false,
                    link: None,
                    outer_close_eof,
                });
            }
            WikidotBlockShell::Align {
                head,
                alignment,
                outer_close_eof,
            } => {
                let head = usize::try_from(head).unwrap_or(usize::MAX);
                self.stack.push(WikidotFrameBuild {
                    head,
                    attributes: wikidot_frame_attributes(&[(
                        "style",
                        alignment.wd_html_style(),
                    )]),
                    children: Vec::new(),
                    scored_div: false,
                    link: None,
                    outer_close_eof,
                });
            }
            WikidotBlockShell::Collapsible {
                head,
                data,
                outer_close_eof,
            } => {
                let head = usize::try_from(head).unwrap_or(usize::MAX);
                let crate::tree::WikidotCollapsibleShellData {
                    start_open,
                    show_text,
                    hide_text,
                    show_top,
                    show_bottom,
                    reopen_heading,
                } = *data;
                self.collapsible_closes.insert(
                    head,
                    WikidotCollapsibleClose {
                        show_bottom,
                        hide_text: hide_text.clone(),
                    },
                );
                let start_depth = self.stack.len();
                self.stack.push(WikidotFrameBuild {
                    head,
                    attributes: wikidot_frame_attributes(&[(
                        "class",
                        "collapsible-block",
                    )]),
                    children: Vec::new(),
                    scored_div: false,
                    link: None,
                    outer_close_eof,
                });
                if let Some(heading) = &reopen_heading
                    && heading.label_had_trailing_space
                    && heading.id.is_some()
                {
                    let empty = reopen_heading_container(Vec::new(), heading);
                    self.top().push(empty);
                }
                if reopen_heading.is_some() {
                    let mut attributes = wikidot_frame_attributes(&[(
                        "class",
                        "collapsible-block-folded",
                    )]);
                    if start_open {
                        attributes.insert("style", Cow::Borrowed("display:none"));
                    }
                    self.stack.push(WikidotFrameBuild {
                        head,
                        attributes,
                        children: Vec::new(),
                        scored_div: false,
                        link: Some(WikidotFrameLink {
                            text: show_text,
                            show: true,
                            spans: Vec::new(),
                            heading: reopen_heading.clone(),
                        }),
                        outer_close_eof,
                    });
                } else {
                    self.push_shell_link(
                        "collapsible-block-folded",
                        start_open,
                        show_text,
                        true,
                        None,
                    );
                }
                let mut unfolded_attributes =
                    wikidot_frame_attributes(&[("class", "collapsible-block-unfolded")]);
                if !start_open {
                    unfolded_attributes.insert("style", Cow::Borrowed("display:none"));
                }
                self.stack.push(WikidotFrameBuild {
                    head,
                    attributes: unfolded_attributes,
                    children: Vec::new(),
                    scored_div: false,
                    link: None,
                    outer_close_eof,
                });
                if show_top {
                    if reopen_heading.is_some() {
                        self.stack.push(WikidotFrameBuild {
                            head,
                            attributes: wikidot_frame_attributes(&[(
                                "class",
                                "collapsible-block-unfolded-link",
                            )]),
                            children: Vec::new(),
                            scored_div: false,
                            link: Some(WikidotFrameLink {
                                text: hide_text,
                                show: false,
                                spans: Vec::new(),
                                heading: reopen_heading.clone(),
                            }),
                            outer_close_eof,
                        });
                    } else {
                        self.push_shell_link(
                            "collapsible-block-unfolded-link",
                            false,
                            hide_text,
                            false,
                            None,
                        );
                    }
                }
                self.stack.push(WikidotFrameBuild {
                    head,
                    attributes: wikidot_frame_attributes(&[(
                        "class",
                        "collapsible-block-content",
                    )]),
                    children: Vec::new(),
                    scored_div: false,
                    link: None,
                    outer_close_eof,
                });
                if let Some(heading) = reopen_heading {
                    let mut attributes = AttributeMap::new();
                    attributes.insert(WIKIDOT_HEADING_REOPEN_MARKER, Cow::Borrowed(""));
                    if let Some(id) = &heading.id {
                        attributes.insert("id", id.clone());
                    }
                    self.heading_frame = Some(WikidotHeadingFrame {
                        attributes,
                        children: Vec::new(),
                    });
                    self.reopen = Some(WikidotReopenState {
                        start_depth,
                        head,
                        heading,
                    });
                }
            }
        }
    }

    fn push_shell_link(
        &mut self,
        class: &'t str,
        hidden: bool,
        text: Option<Cow<'t, str>>,
        show: bool,
        heading: Option<HeadingReopen<'t>>,
    ) {
        let mut attributes = wikidot_frame_attributes(&[("class", class)]);
        if hidden {
            attributes.insert("style", Cow::Borrowed("display:none"));
        }
        let link = WikidotFrameLink {
            text,
            show,
            spans: Vec::new(),
            heading,
        };
        self.top().push(Element::WikidotBlockFrame(Box::new(
            crate::tree::WikidotBlockFrameElement {
                attributes,
                children: Vec::new(),
                collapsible_link: Some(link),
                omit_close: false,
                outer_close_eof: false,
            },
        )));
    }

    fn close_kind(&mut self, kind: WikidotBlockCloseKind<'t>) {
        if self.stack.is_empty()
            && self.config.preserve_close_heads.contains(&kind.head())
        {
            let trailing_raw = match &kind {
                WikidotBlockCloseKind::Div { trailing_raw, .. } => *trailing_raw,
                _ => WikidotTrailingRawShape::Other,
            };
            if matches!(kind, WikidotBlockCloseKind::Div { scored: true, .. }) {
                let _ = self.unwrap_paragraph_before_close(trailing_raw);
            } else {
                self.strip_paragraph_before_close(trailing_raw);
            }
            self.top()
                .push(Element::Partial(PartialElement::WikidotBlockClose(kind)));
            return;
        }
        match kind {
            WikidotBlockCloseKind::Div {
                scored,
                keep_trailing_break,
                trailing_raw,
                pipe_suffix_spaced,
                ..
            } => {
                if !scored && self.stack.is_empty() {
                    self.strip_paragraph_before_close(trailing_raw);
                    if matches!(
                        self.top().as_slice(),
                        [
                            ..,
                            Element::WikidotBlockFrame(frame),
                            Element::LineBreak,
                        ] if frame
                            .attributes
                            .get()
                            .get("class")
                            .is_some_and(|class| {
                                class.as_ref() == "collapsible-block-unfolded-link"
                            })
                    ) {
                        self.top().pop();
                    }
                    self.swallow_next_orphan_break =
                        matches!(self.top().last(), Some(Element::LineBreak));
                    return;
                }
                // PARA-RAW-PROBE: a raw-pair lone-break paragraph keeps
                // its break at the close (unwrapped first when scored,
                // with the exposed break protected from the frame pop);
                // a single raw line's break is a closer artifact.
                let mut keep_break = keep_trailing_break;
                if scored {
                    keep_break |= self.unwrap_paragraph_before_close(trailing_raw);
                    if self.stack.is_empty()
                        && !keep_break
                        && matches!(self.top().last(), Some(Element::LineBreak))
                    {
                        self.top().pop();
                    }
                    if pipe_suffix_spaced
                        && self.stack.is_empty()
                        && matches!(
                            self.top().last(),
                            Some(Element::Text(text)) if !text.ends_with([' ', '\t', '\n'])
                        )
                    {
                        self.orphan_scored_div_space = true;
                    }
                } else {
                    self.strip_paragraph_before_close(trailing_raw);
                }
                // g10res: a crossed-tail terminator keeps the frame's
                // trailing break (u-second-frame probe).
                self.pop_frame(keep_break);
            }
            WikidotBlockCloseKind::CollapsibleCrossedBottom { head, .. } => {
                let head = usize::try_from(head).unwrap_or(usize::MAX);
                self.strip_paragraph_before_close(WikidotTrailingRawShape::Other);
                self.pop_frame(false);
                let close = self.collapsible_closes.remove(&head);
                let (show_bottom, hide_text) = close
                    .map(|close| (close.show_bottom, close.hide_text))
                    .unwrap_or((false, None));
                if show_bottom {
                    self.push_shell_link(
                        "collapsible-block-unfolded-link",
                        false,
                        hide_text,
                        false,
                        None,
                    );
                }
                self.pop_frame(false);
                self.pop_frame(false);
            }
            WikidotBlockCloseKind::Collapsible { head } => {
                let head = usize::try_from(head).unwrap_or(usize::MAX);
                if self.forced_collapsible_closes.remove(&head) {
                    if matches!(self.top().last(), Some(Element::LineBreak)) {
                        self.top().pop();
                    }
                    self.force_close_stray_divs(1);
                    if let Some(close) = self.collapsible_closes.remove(&head)
                        && close.show_bottom
                    {
                        self.push_shell_link(
                            "collapsible-block-unfolded-link",
                            false,
                            close.hide_text,
                            false,
                            None,
                        );
                        let Some(Element::WikidotBlockFrame(frame)) =
                            self.top().last_mut()
                        else {
                            unreachable!("push_shell_link pushed WikidotBlockFrame");
                        };
                        let Some(link) = &mut frame.collapsible_link else {
                            unreachable!("push_shell_link sets collapsible_link");
                        };
                        link.spans.push(AttributeMap::new());
                    }
                    self.force_close_stray_divs(2);
                    return;
                }
                self.strip_paragraph_before_close(WikidotTrailingRawShape::Other);
                self.pop_frame(false);
                let close = self.collapsible_closes.remove(&head);
                let (show_bottom, hide_text) = close
                    .map(|close| (close.show_bottom, close.hide_text))
                    .unwrap_or((false, None));
                if show_bottom {
                    self.push_shell_link(
                        "collapsible-block-unfolded-link",
                        false,
                        hide_text,
                        false,
                        None,
                    );
                }
                self.pop_frame(false);
                self.pop_frame(false);
            }
            WikidotBlockCloseKind::Note { head } => {
                let head = usize::try_from(head).unwrap_or(usize::MAX);
                self.strip_paragraph_before_close(WikidotTrailingRawShape::Other);
                let opened = self.note_opens.remove(&head);
                if self.stack.is_empty() {
                    self.swallow_next_orphan_break =
                        matches!(self.top().last(), Some(Element::LineBreak));
                } else if opened {
                    self.pop_frame(false);
                }
            }
            WikidotBlockCloseKind::Align {
                head,
                crossed_li_tail,
                ..
            } => {
                let head = usize::try_from(head).unwrap_or(usize::MAX);
                self.strip_paragraph_before_close(WikidotTrailingRawShape::Other);
                let trailing_break = crossed_li_tail
                    && self.stack.last().is_some_and(|frame| {
                        frame.head == head
                            && matches!(frame.children.last(), Some(Element::LineBreak))
                    });
                self.pop_frame(false);
                if trailing_break
                    && let Some(Element::WikidotBlockFrame(frame)) = self.top().last_mut()
                    && let Some(Element::Container(paragraph)) = frame.children.last_mut()
                    && paragraph.ctype() == ContainerType::Paragraph
                {
                    paragraph.elements_mut().push(Element::LineBreak);
                }
            }
            WikidotBlockCloseKind::BibliographyCrossed { frames, .. } => {
                for _ in 0..frames {
                    self.pop_frame(false);
                    if let Some(Element::WikidotBlockFrame(frame)) = self.top().last_mut()
                    {
                        frame.omit_close = true;
                    }
                }
            }
        }
    }

    fn strip_paragraph_before_close(&mut self, trailing_raw: WikidotTrailingRawShape) {
        let emptied = match self.top().last_mut() {
            Some(Element::Container(container))
                if container.ctype() == ContainerType::Paragraph
                    && !(container.elements().is_empty()
                        && container.attributes().get().contains_key("style")) =>
            {
                let elements = container.elements_mut();
                // A trailing break is the closer line's own separator
                // when the paragraph holds other content besides it, and
                // also when its sole element is the join break of a
                // single raw line (@@@@ over the closer). A raw pair's
                // join break (@@@@ / @@@@) is content: live renders the
                // paragraph as <p><br></p>, so keep it whole
                // (PARA-RAW-PROBE).
                let lone_break = matches!(elements.as_slice(), [Element::LineBreak])
                    || (trailing_raw == WikidotTrailingRawShape::Single
                        && elements.len() == 2
                        && matches!(
                            elements.first(),
                            Some(Element::Partial(
                                PartialElement::WikidotEmptyInlineOwner
                                    | PartialElement::WikidotEmptyRawSpan
                            ))
                        )
                        && matches!(elements.last(), Some(Element::LineBreak)));
                if (elements.len() > 1
                    || (lone_break && trailing_raw == WikidotTrailingRawShape::Single))
                    && matches!(elements.last(), Some(Element::LineBreak))
                {
                    elements.pop();
                }
                elements_render_empty(elements)
            }
            _ => return,
        };
        if emptied {
            self.top().pop();
        }
    }

    /// Unwraps the trailing paragraph at a scored close. Returns true
    /// when the unwrapped paragraph was a raw-pair lone-break paragraph,
    /// whose exposed break the frame pop must keep (PARA-RAW-PROBE).
    fn unwrap_paragraph_before_close(
        &mut self,
        trailing_raw: WikidotTrailingRawShape,
    ) -> bool {
        let is_paragraph = matches!(
            self.top().last(),
            Some(Element::Container(container))
                if container.ctype() == ContainerType::Paragraph
        );
        if !is_paragraph {
            return false;
        }
        let lone_break = matches!(
            self.top().last(),
            Some(Element::Container(container))
                if matches!(container.elements(), [Element::LineBreak])
        );
        if lone_break && trailing_raw == WikidotTrailingRawShape::Other {
            return false;
        }
        let paragraph = self.top().pop();
        let Some(Element::Container(container)) = paragraph else {
            unreachable!();
        };
        let children = container.elements().to_vec();
        self.top().extend(children);
        lone_break && trailing_raw == WikidotTrailingRawShape::Pair
    }

    fn wrap_note_frame_children(
        attributes: &AttributeMap<'_>,
        children: &mut Vec<Element<'_>>,
    ) {
        let is_note = attributes
            .get()
            .get("class")
            .is_some_and(|value| value.as_ref() == "wiki-note");
        if !is_note || children.is_empty() {
            return;
        }
        if matches!(children.first(), Some(Element::LineBreak)) {
            return;
        }
        let mut previous_break = false;
        for element in children.iter() {
            let inline = match element {
                Element::Text(_) | Element::Footnote(_) => true,
                Element::LineBreak => !previous_break,
                Element::Container(container) => matches!(
                    container.ctype(),
                    ContainerType::Bold
                        | ContainerType::Italics
                        | ContainerType::Underline
                        | ContainerType::Superscript
                        | ContainerType::Subscript
                        | ContainerType::Strikethrough
                        | ContainerType::Monospace
                        | ContainerType::Span
                        | ContainerType::HeadingLabel
                        | ContainerType::Mark
                        | ContainerType::Insertion
                        | ContainerType::Deletion
                        | ContainerType::Hidden
                        | ContainerType::Invisible
                        | ContainerType::Size
                        | ContainerType::Ruby
                        | ContainerType::RubyText
                ),
                _ => false,
            };
            if !inline {
                return;
            }
            previous_break = matches!(element, Element::LineBreak);
        }
        let wrapped = Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            std::mem::take(children),
            AttributeMap::new(),
        )));
        children.push(wrapped);
    }

    fn pop_frame(&mut self, keep_break: bool) {
        self.pop_frame_with_omit_close(keep_break, false);
    }

    fn pop_frame_with_omit_close(&mut self, keep_break: bool, omit_close: bool) {
        let Some(mut frame) = self.stack.pop() else {
            return;
        };
        if frame.scored_div {
            unwrap_scored_frame_edges(&mut frame.children);
        }
        // g10res: a crossed-tail terminator keeps the frame's trailing
        // break (u-second-frame probe). Pop it first so the paragraph
        // forming and row-suffix logic see the usual shape, then put it
        // back unchanged.
        let kept_break =
            keep_break && matches!(frame.children.last(), Some(Element::LineBreak));
        if matches!(frame.children.last(), Some(Element::LineBreak)) {
            frame.children.pop();
        }
        Self::wrap_note_frame_children(&frame.attributes, &mut frame.children);
        let suffix = self.take_row_suffix(&mut frame);
        if frame.link.is_none() && !frame.scored_div {
            form_wikidot_frame_paragraphs(&mut frame.children);
        }
        if kept_break {
            frame.children.push(Element::LineBreak);
        }
        let element =
            Element::WikidotBlockFrame(Box::new(crate::tree::WikidotBlockFrameElement {
                attributes: frame.attributes,
                children: frame.children,
                collapsible_link: frame.link,
                omit_close,
                outer_close_eof: frame.outer_close_eof,
            }));
        self.top().push(element);
        self.top().extend(suffix);
    }

    fn push_tabview(&mut self, items: &mut Vec<TabViewItem<'t>>) {
        let mut closers_to_apply: Vec<(usize, bool)> = Vec::new();
        self.rewrite_tabview_escaping_closers(items, &mut closers_to_apply);
        self.top().push(Element::TabView(mem::take(items)));
        for (head, is_collapsible) in closers_to_apply {
            if is_collapsible {
                self.collapsible_closes.remove(&head);
                while self.stack.last().is_some_and(|frame| frame.head == head) {
                    self.pop_frame_with_omit_close(false, true);
                }
            } else {
                self.note_opens.remove(&head);
                if self.stack.last().is_some_and(|frame| frame.head == head) {
                    self.pop_frame_with_omit_close(false, true);
                }
            }
        }
    }

    fn rewrite_tabview_escaping_closers(
        &mut self,
        items: &mut [TabViewItem<'t>],
        closers_to_apply: &mut Vec<(usize, bool)>,
    ) {
        for item in items.iter_mut() {
            self.rewrite_elements_escaping_closers(item.elements_mut(), closers_to_apply);
        }
    }

    fn rewrite_elements_escaping_closers(
        &mut self,
        elements: &mut [Element<'t>],
        closers_to_apply: &mut Vec<(usize, bool)>,
    ) {
        for element in elements.iter_mut() {
            match element {
                Element::Partial(PartialElement::WikidotBlockClose(kind)) => {
                    let head = kind.head();
                    if self.stack.iter().any(|frame| frame.head == head) {
                        let is_collapsible = matches!(
                            kind,
                            WikidotBlockCloseKind::Collapsible { .. }
                                | WikidotBlockCloseKind::CollapsibleCrossedBottom { .. }
                        );
                        closers_to_apply.push((head, is_collapsible));
                        if matches!(kind, WikidotBlockCloseKind::Collapsible { .. })
                            && let Some(close) = self.collapsible_closes.get(&head)
                            && close.show_bottom
                        {
                            *kind = WikidotBlockCloseKind::CollapsibleCrossedBottom {
                                head: crate::tree::byte_index_u32(head),
                                hide_text: close.hide_text.clone().map(Box::new),
                            };
                        }
                    }
                }
                Element::TabView(nested) => {
                    self.rewrite_tabview_escaping_closers(nested, closers_to_apply);
                }
                _ => {
                    visit_children_mut(element, &mut |children| {
                        self.rewrite_elements_escaping_closers(
                            children,
                            closers_to_apply,
                        );
                    });
                }
            }
        }
    }

    fn take_row_suffix(&self, frame: &mut WikidotFrameBuild<'t>) -> Vec<Element<'t>> {
        if !self.config.row_suffix || !frame_ejects_row_suffix(&frame.attributes) {
            return Vec::new();
        }
        let Some(index) = frame.children.iter().rposition(
            |element| matches!(element, Element::Text(text) if text.as_ref() == "||"),
        ) else {
            return Vec::new();
        };
        if index + 1 != frame.children.len() {
            return Vec::new();
        }
        frame.children.split_off(index)
    }

    fn force_close_stray_divs(&mut self, count: usize) {
        for _ in 0..count {
            if self.stack.is_empty() {
                return;
            }
            let Some(mut frame) = self.stack.pop() else {
                unreachable!();
            };
            if frame.scored_div {
                unwrap_scored_frame_edges(&mut frame.children);
            }
            if matches!(frame.children.last(), Some(Element::LineBreak)) {
                frame.children.pop();
            }
            Self::wrap_note_frame_children(&frame.attributes, &mut frame.children);
            let suffix = self.take_row_suffix(&mut frame);
            if frame.link.is_none() && !frame.scored_div {
                form_wikidot_frame_paragraphs(&mut frame.children);
            }
            let element = Element::WikidotBlockFrame(Box::new(
                crate::tree::WikidotBlockFrameElement {
                    attributes: frame.attributes,
                    children: frame.children,
                    collapsible_link: frame.link,
                    omit_close: false,
                    outer_close_eof: frame.outer_close_eof,
                },
            ));
            self.top().push(element);
            self.top().extend(suffix);
        }
    }

    fn finish(mut self) -> Vec<Element<'t>> {
        if self.swallow_next_orphan_break {
            self.top().pop();
        }
        if let Some(state) = self.reopen.take()
            && let Some(frame) = self.heading_frame.take()
            && (state.heading.id.is_some() || !frame.children.is_empty())
        {
            let element = Element::Container(Box::new(Container::new(
                ContainerType::Header(Heading {
                    level: state.heading.level,
                    has_toc: false,
                }),
                frame.children,
                frame.attributes,
            )));
            match self.stack.last_mut() {
                Some(frame) => frame.children.push(element),
                None => self.output.push(element),
            }
        }
        while let Some(frame) = self.stack.pop() {
            let mut frame = frame;
            if frame.scored_div {
                unwrap_scored_frame_edges(&mut frame.children);
            }
            if !self.config.at_root {
                while matches!(frame.children.last(), Some(Element::LineBreak)) {
                    frame.children.pop();
                }
            }
            if self.config.at_root && frame.outer_close_eof {
                fix_outer_close_eof_breaks(&mut frame.children, false);
            }
            // REFCORR362: a frame whose pair closer was consumed on a
            // heading line is flushed unclosed at end of input, exactly
            // like any other unclosed root frame: live emits no close
            // tag for it (refcorr362 cy02-cy11, dc21-dc28 captures).
            let omit_close =
                self.config.at_root || self.omit_close_heads.contains(&frame.head);
            Self::wrap_note_frame_children(&frame.attributes, &mut frame.children);
            let suffix = self.take_row_suffix(&mut frame);
            if frame.link.is_none() && !frame.scored_div {
                form_wikidot_frame_paragraphs(&mut frame.children);
            }
            let element = Element::WikidotBlockFrame(Box::new(
                crate::tree::WikidotBlockFrameElement {
                    attributes: frame.attributes,
                    children: frame.children,
                    collapsible_link: None,
                    omit_close,
                    outer_close_eof: frame.outer_close_eof,
                },
            ));
            self.top().push(element);
            self.top().extend(suffix);
        }
        self.output
    }
}

/// R2 (v2v4 break accounting, item 82a): an `outer_close_eof` frame's post-
/// list heading-wrapper span carries the final closer's literal plus breaks.
/// The closer line contributes one `<br>`; the block's end contributes one
/// `<br>`; an outer scope boundary absorbs the block-end break (observed as
/// 1 break already present on the terminal closer span); a second list splits
/// the breaks (the closer span is followed by a list — leave it). Gated to
/// root `outer_close_eof` frames only.
///
/// R3 (v2v4 scope items, item 82b), also here:
/// - Scope style: an outer `[[size]]` scope still open over the heading text
///   styles the post-list segment spans (closer span, blank-follower
///   paragraph span, second-list item spans) with its style.
/// - Cancellation: when the heading label contains a completed span-rendered
///   scope close (color/span/size inside the label), live drops the heading
///   wrapper entirely after the list: every post-list segment span dissolves
///   to bare content (closer literal, break, trail text, following
///   paragraph/list content) and R2's added block-end breaks do not exist.
/// - Cancellation without a list (color-no-list follow-up): the same signal
///   drops the wrapper layer on the paragraphs after the barrier heading even
///   when no explicit list follows. The paragraph shell and every nested
///   user element (span/bold/color) survive; only the outer wrapper span
///   layer goes (saved pages muse-probe-fu82-cnl-*, cnl2-*, cnl3-*).
/// - Crossing anchor (anchor-wrap follow-up): an inline anchor scope that
///   crosses the frame close adds one break to the plain post-list wrapper
///   (2 -> 3 after the closer literal); an outer span/size scope absorbs it
///   back to 2. See `fix_crossing_anchor_breaks`.
fn fix_outer_close_eof_breaks<'t>(
    children: &mut Vec<Element<'t>>,
    post_list_crossed_close: bool,
) {
    let signals = outer_close_eof_signals(children);
    if let Some(anchor) = children
        .iter()
        .position(|el| matches!(el, Element::List { .. }))
    {
        if signals.cancelled {
            dissolve_post_list_segments(children, anchor, signals.outer_scope);
            return;
        }
        // B2 (item 82 residual): a close of a list-crossing inline scope inside
        // the frame after the list pops the heading wrapper on live. The frame
        // lowering records it (only when the close precedes the frame's own
        // closer line), and the post-list segments dissolve bare.
        if post_list_crossed_close {
            dissolve_post_list_segments(children, anchor, signals.outer_scope);
            return;
        }
        if fix_crossing_anchor_breaks(children, anchor, signals.outer_scope) {
            return;
        }
        if let Some(attrs) = &signals.outer_size {
            restyle_post_list_segments(children, anchor, attrs);
        }
        if fix_post_list_wrapper_tail(children, anchor) {
            return;
        }
    } else if signals.cancelled {
        dissolve_post_heading_wrapper_spans(children);
        return;
    }
    let closer_idx = children
        .iter()
        .rposition(|el| is_closer_literal_segment(el));
    let Some(idx) = closer_idx else {
        return;
    };
    if children[idx + 1..]
        .iter()
        .any(|el| matches!(el, Element::List { .. }))
    {
        return;
    }
    let followed_by_paragraph = matches!(children.get(idx + 1), Some(Element::Container(c)) if c.ctype() == ContainerType::Paragraph);
    let Some(elements) = post_list_segment_elements_mut(&mut children[idx]) else {
        unreachable!();
    };
    let literal_end = closer_literal_text_len(elements);
    if literal_end == 0 {
        unreachable!();
    }
    let rest: Vec<Element<'t>> = elements.drain(literal_end..).collect();
    if followed_by_paragraph {
        elements.push(Element::LineBreak);
        elements.push(Element::LineBreak);
        let _ = rest;
        return;
    }
    let mut breaks = 0usize;
    let mut has_text = false;
    for el in &rest {
        match el {
            Element::LineBreak => breaks += 1,
            Element::LineBreaks(n) => breaks += n.get() as usize,
            Element::Text(t) if t.trim().is_empty() => {}
            _ => has_text = true,
        }
    }
    if !has_text {
        if breaks == 0 {
            elements.push(Element::LineBreak);
            elements.push(Element::LineBreak);
        } else {
            elements.extend(rest);
        }
    } else {
        // trail-text: closer line break after literal, then content, then
        // block-end breaks. Live: `[[/div]]<br>t<br><br>`.
        // Current rest: `[line-break, text(t)]`. Produce: closer br, t, br, br.
        elements.push(Element::LineBreak);
        let mut content: Vec<Element<'t>> = Vec::new();
        for el in rest {
            if matches!(el, Element::LineBreak | Element::LineBreaks(_))
                && content.is_empty()
            {
                continue;
            }
            content.push(el);
        }
        while matches!(
            content.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) || matches!(content.last(), Some(Element::Text(t)) if t.trim().is_empty())
        {
            content.pop();
        }
        elements.extend(content);
        let block_end_breaks = if signals.outer_scope { 1 } else { 2 };
        for _ in 0..block_end_breaks {
            elements.push(Element::LineBreak);
        }
    }
}

/// R3 scope signals read from a frame's barrier heading (item 82b): whether
/// the heading-wrapper post-list spans dissolve, and which outer scope (if
/// any) styles them. Derived from saved-page live probes
/// (`muse-probe-r382-*`): a completed span-rendered scope close inside the
/// label (color/span/size) kills the wrapper; bold/italic/anchor do not.
#[derive(Default)]
struct R3HeadingSignals<'t> {
    cancelled: bool,
    outer_scope: bool,
    outer_size: Option<AttributeMap<'t>>,
}

fn outer_close_eof_signals<'t>(children: &[Element<'t>]) -> R3HeadingSignals<'t> {
    let Some(heading) = find_barrier_heading(children) else {
        return R3HeadingSignals::default();
    };
    let mut chain: Vec<(ContainerType, Option<AttributeMap<'t>>)> = Vec::new();
    let mut level = heading.elements();
    // The heading wrapper span is the label's first child; a post-closer tail
    // sibling (`[[div]]` literal, a same-line user span) sits beside it and
    // must not hide the signal (cnl3-color-nested-frame,
    // cnl3-color-user-span-same-line). Deeper levels stay single-child.
    let mut first_level = true;
    loop {
        let single_child = level.len() == 1;
        if let Some(Element::Container(c)) = level.first()
            && matches!(c.ctype(), ContainerType::Span | ContainerType::Size)
            && (first_level || single_child)
        {
            let attrs = if c.ctype() == ContainerType::Size {
                Some(c.attributes().clone())
            } else {
                None
            };
            chain.push((c.ctype(), attrs));
            level = c.elements();
            first_level = false;
            continue;
        }
        break;
    }
    if chain.is_empty() {
        return R3HeadingSignals::default();
    }
    // The signal covers the whole heading content: the label inside the
    // implicit wrapper and the post-closer tail siblings that stay in the h1
    // beside the wrapper (cnl4-bold-tail-color, cnl4-plain-tail-span). With a
    // tail present, a Span/Size container in the label may be a scope opened
    // in the label and closed in the tail (a crossing span, not a completed
    // close: `heading/barrier-span-depth` keeps the wrapper), so only a Color
    // counts on the label side.
    let tail = &heading.elements()[1..];
    let label_signal = if tail.is_empty() {
        subtree_has_span_rendered(level)
    } else {
        subtree_has_color(level)
    };
    let cancelled = label_signal || subtree_has_span_rendered(tail);
    let (_, outer) = chain.split_last().expect("chain checked non-empty");
    let outer_scope = !outer.is_empty();
    let outer_size = outer.iter().rev().find_map(|(ctype, attrs)| {
        if *ctype == ContainerType::Size {
            attrs.clone()
        } else {
            None
        }
    });
    R3HeadingSignals {
        cancelled,
        outer_scope,
        outer_size,
    }
}

fn find_barrier_heading<'a, 't>(
    elements: &'a [Element<'t>],
) -> Option<&'a Container<'t>> {
    for element in elements {
        match element {
            Element::Container(container) => {
                if matches!(container.ctype(), ContainerType::Header(_)) {
                    if container
                        .attributes()
                        .get()
                        .contains_key(crate::tree::WIKIDOT_HEADING_BARRIER_MARKER)
                    {
                        return Some(container);
                    }
                    continue;
                }
                if let Some(found) = find_barrier_heading(container.elements()) {
                    return Some(found);
                }
            }
            Element::List { items, .. } => {
                for item in items.iter() {
                    match item {
                        ListItem::Elements { elements, .. } => {
                            if let Some(found) = find_barrier_heading(elements) {
                                return Some(found);
                            }
                        }
                        ListItem::SubList { element } => {
                            let slice = std::slice::from_ref(&**element);
                            if let Some(found) = find_barrier_heading(slice) {
                                return Some(found);
                            }
                        }
                    }
                }
            }
            _ => continue,
        }
    }
    None
}

fn subtree_has_span_rendered<'t>(elements: &[Element<'t>]) -> bool {
    for element in elements {
        match element {
            Element::Color { .. } => return true,
            Element::Container(c)
                if matches!(c.ctype(), ContainerType::Span | ContainerType::Size) =>
            {
                return true;
            }
            _ => {
                if let Some(children) = subtree_children(element)
                    && subtree_has_span_rendered(children)
                {
                    return true;
                }
            }
        }
    }
    false
}

fn restyle_post_list_segments<'t>(
    children: &mut [Element<'t>],
    anchor: usize,
    attrs: &AttributeMap<'t>,
) {
    for element in children[anchor + 1..].iter_mut() {
        match element {
            Element::Container(c) if c.ctype() == ContainerType::Span => {
                let elements = mem::take(c.elements_mut());
                **c = Container::new(ContainerType::Size, elements, attrs.clone());
            }
            Element::Container(c) if c.ctype() == ContainerType::Paragraph => {
                restyle_span_children(c.elements_mut(), attrs);
            }
            Element::List { items, .. } => {
                restyle_list_items(items, attrs);
            }
            _ => {}
        }
    }
}

fn restyle_span_children<'t>(elements: &mut Vec<Element<'t>>, attrs: &AttributeMap<'t>) {
    for element in elements.iter_mut() {
        match element {
            Element::Container(c) if c.ctype() == ContainerType::Span => {
                let inner = mem::take(c.elements_mut());
                **c = Container::new(ContainerType::Size, inner, attrs.clone());
            }
            Element::List { items, .. } => {
                restyle_list_items(items, attrs);
            }
            _ => {}
        }
    }
}

fn restyle_list_items<'t>(items: &mut Vec<ListItem<'t>>, attrs: &AttributeMap<'t>) {
    for item in items.iter_mut() {
        match item {
            ListItem::Elements { elements, .. } => {
                restyle_span_children(elements, attrs);
            }
            ListItem::SubList { element } => {
                let mut single = vec![mem::replace(
                    &mut **element,
                    Element::Text(Cow::Borrowed("")),
                )];
                restyle_span_children(&mut single, attrs);
                let Some(inner) = single.pop() else {
                    unreachable!();
                };
                **element = inner;
            }
        }
    }
}

/// No-list cancellation (color-no-list follow-up): the heading label's
/// completed span-rendered scope close also kills the heading wrapper when no
/// explicit list follows the barrier heading. Live keeps the paragraph and
/// every nested user element; only the outer wrapper span layer is dropped
/// (saved pages: `cnl-color` `<p>[[/div]]</p>`, `cnl2-color-userspan`
/// `<p><span>z</span><br>[[/div]]</p>`, `cnl-color-trail`
/// `<p>t<br>[[/div]]</p>`, `cnl-color-outerspan`
/// `<p>[[/div]]<br></p>`). Bold/italic/anchor/plain labels keep the wrapper,
/// so this runs only under the cancellation signal.
fn dissolve_post_heading_wrapper_spans<'t>(children: &mut Vec<Element<'t>>) {
    let Some(heading) = children.iter().position(|element| {
        matches!(
            element,
            Element::Container(container)
                if matches!(container.ctype(), ContainerType::Header(_))
                    && container
                        .attributes()
                        .get()
                        .contains_key(crate::tree::WIKIDOT_HEADING_BARRIER_MARKER)
        )
    }) else {
        return;
    };
    let tail: Vec<Element<'t>> = children.split_off(heading + 1);
    let mut out = Vec::with_capacity(tail.len());
    for element in tail {
        dissolve_post_heading_wrapper_element(element, &mut out);
    }
    children.extend(out);
}

/// One post-heading element under a cancelled barrier heading. The implicit
/// heading wrapper span reopens around every post-heading block on live and
/// then dissolves, layer by layer: inside a nested block frame's paragraph
/// (cnl4-nested-frame-tail-span renders the nested div body as `<p>y</p>`), in
/// its own tail segment (`<br>[[/div]]` bare after the nested block), and in
/// direct paragraphs. User elements carry attributes and survive; only the
/// bare wrapper span layer goes.
fn dissolve_post_heading_wrapper_element<'t>(
    element: Element<'t>,
    out: &mut Vec<Element<'t>>,
) {
    let Element::Container(mut container) = element else {
        out.push(element);
        return;
    };
    match container.ctype() {
        ContainerType::Paragraph => {
            let elements = container.elements_mut();
            if let [Element::Container(span)] = elements.as_mut_slice()
                && span.ctype() == ContainerType::Span
                && span.attributes().get().is_empty()
            {
                *elements = mem::take(span.elements_mut());
            }
            out.push(Element::Container(container));
        }
        ContainerType::Span if container.attributes().get().is_empty() => {
            out.extend(Vec::<Element<'t>>::from(*container));
        }
        ContainerType::Div | ContainerType::Note | ContainerType::Blockquote => {
            let mut nested = Vec::with_capacity(container.elements().len());
            for child in mem::take(container.elements_mut()) {
                dissolve_post_heading_wrapper_element(child, &mut nested);
            }
            *container.elements_mut() = nested;
            out.push(Element::Container(container));
        }
        _ => out.push(Element::Container(container)),
    }
}

fn closer_literal_end_index(elements: &[Element<'_>]) -> Option<usize> {
    for (start, element) in elements.iter().enumerate() {
        if !matches!(element, Element::Text(_)) {
            continue;
        }
        let mut text = String::new();
        for (offset, element) in elements[start..].iter().enumerate() {
            let Element::Text(piece) = element else {
                break;
            };
            text.push_str(piece);
            if text == "[[/div]]" || text == "[[/note]]" || text == "[[/collapsible]]" {
                return Some(start + offset + 1);
            }
            if !("[[/div]]".starts_with(&text)
                || "[[/note]]".starts_with(&text)
                || "[[/collapsible]]".starts_with(&text))
            {
                break;
            }
        }
    }
    None
}

/// Post-list wrapper tail (B2/P families, item 82 residual): live ends the
/// post-list wrapper segment with two breaks after the frame's closer literal.
/// R2 covers the literal-leading wrapper; this covers the wrapper whose content
/// precedes the literal (post-list text, a user inline scope pair) and the
/// straddling anchor that holds the literal, plus the blank-follower shape
/// whose literal lands in the next paragraph. Saved pages:
/// muse-probe-fu82-aw3-anchor-postlist-closed,
/// muse-probe-fu82-aw4-anchor-postlist-closed-ownline,
/// muse-probe-fu82-aw4-anchor-postlist-open, muse-probe-b2-p-*,
/// muse-probe-b2-s-span-postlist-pair, muse-probe-b2-a-close-inside-li2.
fn fix_post_list_wrapper_tail<'t>(children: &mut [Element<'t>], anchor: usize) -> bool {
    let Some(index) = children[anchor + 1..]
        .iter()
        .position(|element| post_list_segment_elements(element).is_some())
    else {
        return false;
    };
    let index = anchor + 1 + index;
    let next_holds_literal = matches!(
        children.get(index + 1),
        Some(Element::Container(container))
            if container.ctype() == ContainerType::Paragraph
                && elements_have_closer_literal(container.elements())
    );
    let Some(elements) = post_list_segment_elements_mut(&mut children[index]) else {
        unreachable!();
    };
    if closer_literal_text_len(elements) > 0 {
        return false;
    }
    if let Some(literal_end) = closer_literal_end_index(elements) {
        let tail_is_breaks = elements[literal_end..].iter().all(|element| {
            matches!(element, Element::LineBreak | Element::LineBreaks(_))
                || matches!(element, Element::Text(text) if text.trim().is_empty())
        });
        if !tail_is_breaks {
            return false;
        }
        elements.truncate(literal_end);
        push_wrapper_tail_breaks(elements);
        return true;
    }
    let last_is_anchor = elements
        .iter()
        .rev()
        .find(|element| !is_blank_wrapper_element(element))
        .is_some_and(|element| matches!(element, Element::Anchor { .. }));
    let holds_literal = elements.iter().any(subtree_has_closer_literal);
    if last_is_anchor && (holds_literal || next_holds_literal) {
        push_wrapper_tail_breaks(elements);
        return true;
    }
    false
}

fn is_blank_wrapper_element(element: &Element<'_>) -> bool {
    matches!(element, Element::LineBreak | Element::LineBreaks(_))
        || matches!(element, Element::Text(text) if text.trim().is_empty())
}

fn push_wrapper_tail_breaks<'t>(elements: &mut Vec<Element<'t>>) {
    while elements.last().is_some_and(is_blank_wrapper_element) {
        elements.pop();
    }
    elements.push(Element::LineBreak);
    elements.push(Element::LineBreak);
}

fn elements_have_closer_literal(elements: &[Element<'_>]) -> bool {
    closer_literal_end_index(elements).is_some()
        || elements.iter().any(subtree_has_closer_literal)
}

fn subtree_has_closer_literal(element: &Element<'_>) -> bool {
    match element {
        Element::Container(container) => {
            elements_have_closer_literal(container.elements())
        }
        Element::Anchor { elements, .. } => elements_have_closer_literal(elements),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            elements_have_closer_literal(elements)
        }
        _ => false,
    }
}

/// The wrapper died on live: splice every post-list segment span's content
/// into place, bare. The closer span loses the block-end break R2 would
/// have added (its content is kept as lowered, modulo trailing break/space
/// trimming and one block-end break left when an outer scope is open).
/// Split closer spans (followed by a list) keep their as-lowered content.
fn dissolve_post_list_segments<'t>(
    children: &mut Vec<Element<'t>>,
    anchor: usize,
    outer_scope: bool,
) {
    if let Some(idx) = children.iter().rposition(|el| is_closer_literal_span(el)) {
        let split = children[idx + 1..]
            .iter()
            .any(|el| matches!(el, Element::List { .. }));
        let blank_follower = matches!(
            children.get(idx + 1),
            Some(Element::Container(c)) if c.ctype() == ContainerType::Paragraph
        );
        if !split {
            let Element::Container(container) = &mut children[idx] else {
                unreachable!("checked by is_closer_literal_span")
            };
            let elements = container.elements_mut();
            while matches!(
                elements.last(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            ) || matches!(elements.last(), Some(Element::Text(t)) if t.trim().is_empty())
            {
                elements.pop();
            }
            if !blank_follower && outer_scope {
                elements.push(Element::LineBreak);
            }
        }
    }
    let mut out: Vec<Element<'t>> = Vec::with_capacity(children.len());
    for (i, element) in mem::take(children).into_iter().enumerate() {
        if i <= anchor {
            out.push(element);
            continue;
        }
        out.extend(dissolve_element(element));
    }
    *children = out;
}

fn dissolve_element<'t>(element: Element<'t>) -> Vec<Element<'t>> {
    match element {
        Element::Container(c) if c.ctype() == ContainerType::Span => {
            if !c.elements().is_empty()
                && c.elements().iter().all(|element| {
                    matches!(element, Element::Text(text) if text.trim().is_empty())
                })
            {
                // A whitespace-only post-list wrapper segment (blank-follower
                // B2 shape) leaves nothing behind on live. Break-only segments
                // keep their break (second-list shape).
                return Vec::new();
            }
            Vec::<Element<'t>>::from(*c)
        }
        Element::Container(mut c) if c.ctype() == ContainerType::Paragraph => {
            dissolve_span_children(c.elements_mut());
            vec![Element::Container(c)]
        }
        Element::List { .. } => {
            let mut element = element;
            let Element::List { items, .. } = &mut element else {
                unreachable!();
            };
            dissolve_list_items(items);
            vec![element]
        }
        other => vec![other],
    }
}

fn dissolve_span_children(elements: &mut Vec<Element<'_>>) {
    let mut out: Vec<Element<'_>> = Vec::new();
    for element in mem::take(elements) {
        match element {
            Element::Container(c) if c.ctype() == ContainerType::Span => {
                out.extend(Vec::<Element<'_>>::from(*c));
            }
            Element::Container(mut c) if c.ctype() == ContainerType::Paragraph => {
                dissolve_span_children(c.elements_mut());
                out.push(Element::Container(c));
            }
            Element::List { .. } => {
                let mut element = element;
                let Element::List { items, .. } = &mut element else {
                    unreachable!();
                };
                dissolve_list_items(items);
                out.push(element);
            }
            other => out.push(other),
        }
    }
    *elements = out;
}

fn dissolve_list_items(items: &mut Vec<ListItem<'_>>) {
    for item in items.iter_mut() {
        match item {
            ListItem::Elements { elements, .. } => {
                dissolve_span_children(elements);
            }
            ListItem::SubList { element } => {
                let mut single = vec![mem::replace(
                    &mut **element,
                    Element::Text(Cow::Borrowed("")),
                )];
                dissolve_span_children(&mut single);
                if let Some(inner) = single.pop() {
                    **element = inner;
                }
            }
        }
    }
}

/// The elements of a post-list wrapper segment: a direct Span/Size container,
/// or the Span/Size wrapper an inline anchor carries. Live nests
/// `<a><span>[[/div]]<br><br></span></a>` when a crossing anchor holds the
/// heading wrapper into the post-list tail
/// (aw-anchor-close-on-heading, li-close-on-heading-postlist-trail).
fn post_list_segment_elements<'a, 't>(
    element: &'a Element<'t>,
) -> Option<&'a [Element<'t>]> {
    match element {
        Element::Container(container)
            if matches!(container.ctype(), ContainerType::Span | ContainerType::Size) =>
        {
            Some(container.elements())
        }
        Element::Anchor { elements, .. } => match elements.as_slice() {
            [Element::Container(container)]
                if matches!(
                    container.ctype(),
                    ContainerType::Span | ContainerType::Size
                ) =>
            {
                Some(container.elements())
            }
            _ => None,
        },
        _ => None,
    }
}

fn post_list_segment_elements_mut<'a, 't>(
    element: &'a mut Element<'t>,
) -> Option<&'a mut Vec<Element<'t>>> {
    match element {
        Element::Container(container)
            if matches!(container.ctype(), ContainerType::Span | ContainerType::Size) =>
        {
            Some(container.elements_mut())
        }
        Element::Anchor { elements, .. } => match elements.as_mut_slice() {
            [Element::Container(container)]
                if matches!(
                    container.ctype(),
                    ContainerType::Span | ContainerType::Size
                ) =>
            {
                Some(container.elements_mut())
            }
            _ => None,
        },
        _ => None,
    }
}

fn is_closer_literal_segment(el: &Element<'_>) -> bool {
    post_list_segment_elements(el)
        .is_some_and(|elements| closer_literal_text_len(elements) > 0)
}

fn is_closer_literal_span(el: &Element<'_>) -> bool {
    let Element::Container(c) = el else {
        return false;
    };
    if !matches!(c.ctype(), ContainerType::Span | ContainerType::Size) {
        return false;
    }
    closer_literal_text_len(c.elements()) > 0
}

fn closer_literal_text_len(elements: &[Element<'_>]) -> usize {
    let mut s = String::new();
    let mut end;
    for (i, el) in elements.iter().enumerate() {
        if let Element::Text(t) = el {
            s.push_str(t);
            end = i + 1;
            if s == "[[/div]]" || s == "[[/note]]" || s == "[[/collapsible]]" {
                return end;
            }
            if "[[/div]]".starts_with(&s)
                || "[[/note]]".starts_with(&s)
                || "[[/collapsible]]".starts_with(&s)
            {
                continue;
            }
            return 0;
        } else {
            return 0;
        }
    }
    0
}

fn form_wikidot_frame_paragraphs<'t>(children: &mut Vec<Element<'t>>) {
    if children.iter().any(|element| {
        matches!(element, Element::Container(container) if container.ctype() == ContainerType::Paragraph)
    }) {
        return;
    }
    fn is_break(element: &Element<'_>) -> bool {
        matches!(element, Element::LineBreak | Element::LineBreaks(_))
    }
    let stretch_end = children
        .iter()
        .position(|element| !element.paragraph_safe())
        .unwrap_or(children.len());
    fn is_void(element: &Element<'_>) -> bool {
        match element {
            Element::WikidotBlockFrame(frame) if frame.collapsible_link.is_none() => {
                frame.children.iter().all(is_void)
            }
            Element::Container(container) => container.elements().iter().all(is_void),
            Element::Text(text) => text.is_empty(),
            _ => false,
        }
    }
    let qualifies = stretch_end == children.len()
        || matches!(
            children.get(stretch_end),
            Some(Element::Container(container)) if matches!(container.ctype(), ContainerType::Header(_))
        )
        || children[stretch_end..].iter().all(is_void);
    if !qualifies {
        return;
    }
    if stretch_end == children.len()
        && matches!(children.last(), Some(Element::LineBreaks(count)) if count.get() == 1)
    {
        return;
    }
    if matches!(
        children.get(stretch_end),
        Some(Element::Container(container))
            if matches!(container.ctype(), ContainerType::Header(_))
    ) && matches!(
        children[..stretch_end],
        [.., Element::LineBreak, Element::LineBreak] | [.., Element::LineBreaks(_)]
    ) {
        return;
    }
    fn flush<'t>(run: &mut Vec<Element<'t>>, out: &mut Vec<Element<'t>>) {
        if run.iter().all(is_break) {
            out.append(run);
            return;
        }
        while run.first().is_some_and(is_break) {
            run.remove(0);
        }
        while run.last().is_some_and(is_break) {
            run.pop();
        }
        let bare_scored_after_block = matches!(
            run.first(),
            Some(Element::Partial(
                PartialElement::InlineSpanOpen(attributes, ..)
                    | PartialElement::InlineAnchorOpen(attributes, ..)
            )) if attributes
                .get()
                .contains_key(WIKIDOT_SCORE_BARE_AFTER_BLOCK_ATTRIBUTE)
        );
        if bare_scored_after_block
            || run.iter().any(
                crate::parsing::paragraph::ParagraphStack::wikidot_element_contains_unaligned_image,
            )
        {
            out.append(run);
        } else {
            out.push(Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                mem::take(run),
                AttributeMap::new(),
            ))));
        }
    }
    let rest: Vec<Element<'t>> = children.split_off(stretch_end);
    let stretch: Vec<Element<'t>> = mem::take(children);
    let mut out: Vec<Element<'t>> = Vec::with_capacity(stretch.len() + rest.len());
    let mut run: Vec<Element<'t>> = Vec::new();
    let mut break_run = 0_u32;
    for element in stretch {
        let breaks = match &element {
            Element::LineBreak => Some(1),
            Element::LineBreaks(count) => Some(count.get()),
            _ => None,
        };
        if let Some(units) = breaks {
            break_run += units;
            if break_run >= 2 && run.iter().any(|element| !is_break(element)) {
                flush(&mut run, &mut out);
                break_run = 0;
                continue;
            }
            run.push(element);
            continue;
        }
        break_run = 0;
        if is_wikidot_aligned_image(&element) {
            flush(&mut run, &mut out);
            out.push(element);
            continue;
        }
        run.push(element);
    }
    flush(&mut run, &mut out);
    out.extend(rest);
    *children = out;
}

fn frame_ejects_row_suffix(attributes: &AttributeMap<'_>) -> bool {
    let class = attributes
        .get()
        .get("class")
        .map(|value| value.as_ref())
        .unwrap_or("");
    !matches!(
        class,
        "collapsible-block"
            | "collapsible-block-folded"
            | "collapsible-block-unfolded"
            | "collapsible-block-unfolded-link"
    )
}

fn build_wikidot_bibliography_frames<'t>(
    elements: &mut Vec<Element<'t>>,
    row_suffix: bool,
) {
    for element in elements.iter_mut() {
        visit_children_mut(element, &mut |children| {
            build_wikidot_block_frames(children, false, row_suffix);
        });
    }
    if !elements.iter().any(is_wikidot_block_partial) {
        return;
    }
    let mut assembly = WikidotFrameAssembly::new(false, row_suffix);
    for element in mem::take(elements) {
        match element {
            Element::Partial(PartialElement::WikidotBlockClose(_))
                if assembly.stack.is_empty() =>
            {
                assembly.output.push(element);
            }
            element => assembly.push(element),
        }
    }
    *elements = assembly.finish();
}

fn collect_elements_close_heads(elements: &[Element<'_>], heads: &mut BTreeSet<usize>) {
    for element in elements {
        match element {
            Element::Partial(PartialElement::WikidotBlockClose(kind)) => {
                heads.insert(kind.head());
            }
            Element::TabView(items) => {
                for item in items {
                    collect_elements_close_heads(item.elements(), heads);
                }
            }
            _ => visit_children(element, &mut |children| {
                collect_elements_close_heads(children, heads);
            }),
        }
    }
}

fn build_wikidot_tabview_frames<'t>(
    items: &mut [TabViewItem<'t>],
    row_suffix: bool,
    enclosing_heads: &BTreeSet<usize>,
) {
    for item in items.iter_mut() {
        let mut tab_heads = enclosing_heads.clone();
        for element in item.elements() {
            if let Element::Partial(PartialElement::WikidotBlockOpen(shell)) = element {
                tab_heads.insert(shell.head_byte());
            }
        }
        for element in item.elements_mut() {
            if let Element::TabView(nested) = element {
                build_wikidot_tabview_frames(nested, row_suffix, &tab_heads);
            } else if !matches!(element, Element::Table(_)) {
                visit_children_mut(element, &mut |children| {
                    build_wikidot_block_frames_with_heads(
                        children, false, row_suffix, &tab_heads,
                    );
                });
            } else {
                visit_children_mut(element, &mut |children| {
                    build_wikidot_block_frames(children, false, row_suffix);
                });
            }
        }
    }
    let open_heads_per_tab: Vec<BTreeSet<usize>> = items
        .iter()
        .map(|item| {
            item.elements()
                .iter()
                .filter_map(|element| match element {
                    Element::Partial(PartialElement::WikidotBlockOpen(shell)) => {
                        Some(shell.head_byte())
                    }
                    _ => None,
                })
                .collect()
        })
        .collect();
    let close_heads_per_tab: Vec<BTreeSet<usize>> = items
        .iter()
        .map(|item| {
            let mut heads = BTreeSet::new();
            collect_elements_close_heads(item.elements(), &mut heads);
            heads
        })
        .collect();
    let mut earlier_open_heads = enclosing_heads.clone();
    for (idx, item) in items.iter_mut().enumerate() {
        let elements = item.elements_mut();
        if elements.iter().any(is_wikidot_block_partial) {
            let mut available_open_heads = earlier_open_heads.clone();
            available_open_heads.extend(open_heads_per_tab[idx].iter().copied());
            let mut later_close_heads = BTreeSet::new();
            for later in &close_heads_per_tab[idx + 1..] {
                later_close_heads.extend(
                    later
                        .iter()
                        .copied()
                        .filter(|head| available_open_heads.contains(head)),
                );
            }
            let mut assembly = WikidotFrameAssembly::new(false, row_suffix);
            assembly.config.preserve_close_heads = earlier_open_heads.clone();
            assembly.omit_close_heads = later_close_heads;
            for element in mem::take(elements) {
                assembly.push(element);
            }
            *elements = assembly.finish();
        }
        earlier_open_heads.extend(open_heads_per_tab[idx].iter().copied());
    }
}

fn build_wikidot_block_frames<'t>(
    elements: &mut Vec<Element<'t>>,
    at_root: bool,
    row_suffix: bool,
) {
    build_wikidot_block_frames_with_heads(
        elements,
        at_root,
        row_suffix,
        &BTreeSet::new(),
    );
}

fn build_wikidot_block_frames_with_heads<'t>(
    elements: &mut Vec<Element<'t>>,
    at_root: bool,
    row_suffix: bool,
    enclosing_heads: &BTreeSet<usize>,
) {
    let mut child_heads = enclosing_heads.clone();
    for element in elements.iter() {
        if let Element::Partial(PartialElement::WikidotBlockOpen(shell)) = element {
            child_heads.insert(shell.head_byte());
        }
    }
    for element in elements.iter_mut() {
        if let Element::TabView(items) = element {
            build_wikidot_tabview_frames(items, row_suffix, &child_heads);
        } else if !matches!(element, Element::Table(_)) {
            visit_children_mut(element, &mut |children| {
                build_wikidot_block_frames_with_heads(
                    children,
                    false,
                    row_suffix,
                    &child_heads,
                );
            });
        } else {
            visit_children_mut(element, &mut |children| {
                build_wikidot_block_frames(children, false, row_suffix);
            });
        }
    }
    if !elements.iter().any(is_wikidot_block_partial) {
        return;
    }
    let mut assembly = WikidotFrameAssembly::new(at_root, row_suffix);
    for element in mem::take(elements) {
        assembly.push(element);
    }
    *elements = assembly.finish();
}

#[cfg(test)]
mod targeted_inline_scope_tests {
    use super::*;
    use crate::data::PageRef;
    use crate::tree::{
        CollapsibleElement, HeadingLevel, IncludeElement, ListType, RubyText, Tab, Table,
        VariableMap, WikidotBlockFrameElement,
    };

    fn text(value: &'static str) -> Element<'static> {
        Element::Text(Cow::Borrowed(value))
    }

    fn list(items: Vec<ListItem<'static>>, explicit: bool) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            items: Box::new(items),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: explicit,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }
    }

    fn item(elements: Vec<Element<'static>>) -> ListItem<'static> {
        ListItem::Elements {
            elements: Box::new(elements),
            attributes: AttributeMap::new(),
        }
    }

    fn paragraph(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            elements,
            AttributeMap::new(),
        )))
    }

    fn span_container(
        attributes: AttributeMap<'static>,
        elements: Vec<Element<'static>>,
    ) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Span,
            elements,
            attributes,
        )))
    }

    fn span_wrapper(attributes: AttributeMap<'static>) -> ScopeWrapper<'static> {
        ScopeWrapper::Container {
            ctype: ContainerType::Span,
            attributes,
        }
    }

    fn table(table_type: TableType) -> Element<'static> {
        Element::Table(Box::new(Table {
            table_type,
            attributes: AttributeMap::new(),
            rows: Vec::new(),
        }))
    }

    #[test]
    fn active_scope_helpers_cover_retirement_and_span_queries() {
        let mut tidy = ActiveScopes::default();
        tidy.tidy_close(InlineTag::Span);

        let mut pending = ActiveScopes::default();
        pending.push(ScopeKind::Span, span_wrapper(AttributeMap::new()), false);
        let position = pending.active_tail.unwrap();
        pending.heading.wrapper = Some(position);
        assert_eq!(pending.pop_pending_above_heading_wrapper(), None);

        let mut span_above = ActiveScopes::default();
        span_above.push(ScopeKind::Span, span_wrapper(AttributeMap::new()), false);
        let below = span_above.active_tail.unwrap();
        span_above.push(ScopeKind::Span, span_wrapper(AttributeMap::new()), false);
        span_above.heading.wrapper = Some(below);
        assert_eq!(
            span_above.pop_pending_above_heading_wrapper(),
            span_above.active_tail
        );

        let mut non_span = ActiveScopes::default();
        non_span.push(
            ScopeKind::Anchor,
            ScopeWrapper::Anchor {
                attributes: AttributeMap::new(),
                target: None,
            },
            false,
        );
        non_span.heading.wrapper = Some(usize::MAX);
        assert_eq!(non_span.pop_pending_above_heading_wrapper(), None);

        let mut active = ActiveScopes::default();
        active.push(
            ScopeKind::Color,
            ScopeWrapper::Color {
                color: cow!("red"),
                background: false,
            },
            false,
        );
        active.retire_innermost_color_scope();
        assert!(!active.has_active_scope());

        active.push(ScopeKind::Size, span_wrapper(AttributeMap::new()), false);
        active.retire_size_scopes();
        assert!(!active.has_active_scope());
        assert!(active.copies_from(usize::MAX).is_empty());

        active.push(ScopeKind::Span, span_wrapper(AttributeMap::new()), false);
        let tail = active.active_tail.unwrap();
        active.kill_from(tail);
        assert!(!active.has_active_scope());

        active.push_with_origin(
            ScopeKind::Span,
            span_wrapper(AttributeMap::new()),
            false,
            7,
        );
        active.push_with_origin(
            ScopeKind::Span,
            span_wrapper(AttributeMap::new()),
            false,
            9,
        );
        active.retire_scope_by_lineage(7);
        assert_eq!(active.iter_active_rev().count(), 1);
    }

    #[test]
    fn active_scope_wrapper_queries_skip_color_and_anchor_variants() {
        let mut active = ActiveScopes::default();
        let attributes = AttributeMap::new();
        active.push(
            ScopeKind::Span,
            ScopeWrapper::Container {
                ctype: ContainerType::Span,
                attributes: attributes.clone(),
            },
            false,
        );
        active.push(
            ScopeKind::Span,
            ScopeWrapper::Color {
                color: cow!("red"),
                background: false,
            },
            false,
        );
        active.push(
            ScopeKind::Span,
            ScopeWrapper::Anchor {
                attributes: attributes.clone(),
                target: None,
            },
            false,
        );
        active.push(
            ScopeKind::Size,
            ScopeWrapper::Container {
                ctype: ContainerType::Size,
                attributes: attributes.clone(),
            },
            false,
        );
        active.push(
            ScopeKind::Size,
            ScopeWrapper::Color {
                color: cow!("blue"),
                background: false,
            },
            false,
        );
        active.push(
            ScopeKind::Size,
            ScopeWrapper::Anchor {
                attributes,
                target: None,
            },
            false,
        );
        assert_eq!(active.wikidot_label_spans().len(), 2);
        assert_eq!(active.wikidot_size_label_spans().len(), 1);
        assert_eq!(active.scope_wrappers().len(), 2);
    }

    #[test]
    fn repair_blockquote_crossed_malformed_block_covers_crossing_and_non_crossing() {
        let outer = || {
            Element::Container(Box::new(Container::new(
                ContainerType::Bold,
                vec![Element::LineBreak, Element::LineBreak],
                AttributeMap::new(),
            )))
        };
        let mut crossing = vec![outer(), text(" "), text("[["), text("x"), text("]]")];
        repair_wikidot_blockquote_crossed_malformed_block(&mut crossing, true);
        assert_eq!(crossing.len(), 4);

        let mut non_crossing = vec![outer(), text("x"), text("y"), text("z")];
        repair_wikidot_blockquote_crossed_malformed_block(&mut non_crossing, true);
        assert_eq!(non_crossing.len(), 4);
    }

    #[test]
    fn scan_tree_features_visits_include_and_partial_tab_payloads() {
        let elements = vec![
            Element::Include(Box::new(IncludeElement {
                paragraph_safe: true,
                variables: VariableMap::new(),
                location: PageRef::page_only("target"),
                elements: vec![Element::LiteralText(cow!("included"))],
            })),
            Element::Partial(PartialElement::ListItem(ListItem::SubList {
                element: Box::new(Element::LiteralText(cow!("sublist"))),
            })),
            Element::Partial(PartialElement::Tab(Box::new(Tab {
                label: cow!("tab"),
                elements: vec![Element::LiteralText(cow!("tab"))],
                wikidot_label_spans: Vec::new(),
                wikidot_row_cut: None,
            }))),
            Element::Partial(PartialElement::RubyText(Box::new(RubyText {
                attributes: AttributeMap::new(),
                elements: vec![Element::LiteralText(cow!("ruby"))],
            }))),
        ];
        assert_ne!(scan_tree_features(&elements) & TREE_FEAT_LITERAL_TEXT, 0);
    }

    #[test]
    fn frame_and_tail_helpers_cover_simple_guards() {
        assert!(!block_chunk_prefix_frame_resets_item(&table(
            TableType::Simple
        )));
        assert!(tail_paragraph_is_break_only(&[Element::Delayed(
            crate::delayed::DelayedElement::discarded_control_boundary()
        )]));
    }

    #[test]
    fn rewrite_list_close_tail_paragraphs_covers_blank_break_bare_and_lead() {
        let marked_list = |marker: &str| {
            let mut attributes = AttributeMap::new();
            attributes.insert(marker, Cow::Borrowed(""));
            Element::List {
                ltype: ListType::Bullet,
                items: Box::new(Vec::new()),
                attributes,
                wikidot_explicit_block: true,
                wikidot_unclosed: false,
                wikidot_marker_head_spawn: false,
            }
        };

        let mut blank_drop = vec![
            marked_list(WIKIDOT_SPAN_LIST_CLOSE_TAIL_BLANK_MARKER),
            paragraph(vec![Element::LineBreak]),
        ];
        rewrite_list_close_tail_paragraphs(&mut blank_drop);
        assert_eq!(blank_drop.len(), 1);

        let mut blank_keep = vec![
            marked_list(WIKIDOT_SPAN_LIST_CLOSE_TAIL_BLANK_MARKER),
            paragraph(vec![text("kept")]),
        ];
        rewrite_list_close_tail_paragraphs(&mut blank_keep);
        assert_eq!(blank_keep.len(), 2);

        let mut break_tail = vec![
            marked_list(WIKIDOT_SPAN_LIST_CLOSE_TAIL_BREAK_MARKER),
            paragraph(vec![text("kept")]),
        ];
        rewrite_list_close_tail_paragraphs(&mut break_tail);
        assert_eq!(break_tail.len(), 2);
        let attributes = test_list_attributes(&break_tail[0]).unwrap();
        assert!(
            !attributes
                .get()
                .contains_key(WIKIDOT_SPAN_LIST_CLOSE_TAIL_BREAK_MARKER)
        );

        let mut bare_text = vec![
            marked_list(WIKIDOT_SPAN_LIST_CLOSE_TAIL_BARE_MARKER),
            text("not a paragraph"),
        ];
        rewrite_list_close_tail_paragraphs(&mut bare_text);
        assert_eq!(bare_text.len(), 2);

        let mut lead = vec![
            marked_list(WIKIDOT_SPAN_LIST_CLOSE_TAIL_LEAD_MARKER),
            paragraph(vec![text("content")]),
        ];
        rewrite_list_close_tail_paragraphs(&mut lead);
        assert_eq!(lead.len(), 3);
        assert_eq!(lead[1], Element::LineBreak);
        assert_eq!(lead[2], text("content"));
    }

    #[test]
    fn pending_scopes_close_removes_weak_pairs_in_declared_order() {
        let mut pending = PendingScopes::default();
        pending.weak.push(WeakPair {
            class: ScopeClass::Size,
            open: 2,
            close: 3,
        });
        pending.weak.push(WeakPair {
            class: ScopeClass::Size,
            open: 0,
            close: 1,
        });
        let mut valid = BTreeSet::new();
        let mut ordinal = 10;
        pending.close(ScopeClass::Size, &mut ordinal, &mut valid, false);
        assert!(pending.weak.is_empty());
        assert_eq!(ordinal, 11);
    }

    #[test]
    fn stopped_plain_helpers_skip_non_lists_and_sublist_items() {
        let span = span_container(AttributeMap::new(), vec![text("x")]);
        assert!(stopped_plain_item(&[span]));

        let mut segments = vec![text("plain")];
        wrap_stopped_plain_items(&mut segments, ContainerType::Bold);
        assert_eq!(segments, vec![text("plain")]);

        let mut list_segment = vec![Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::SubList {
                element: Box::new(text("sub")),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }];
        wrap_stopped_plain_items(&mut list_segment, ContainerType::Bold);
        assert!(matches!(list_segment[0], Element::List { .. }));
    }

    #[test]
    fn flatten_crossing_wraps_stopped_foster_after_dead_anchor_scope() {
        let mut attributes = AttributeMap::new();
        attributes.insert(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER, Cow::Borrowed(""));
        let foster = Element::Container(Box::new(Container::new(
            ContainerType::Italics,
            vec![list(vec![item(vec![text("body")])], true)],
            attributes,
        )));
        let mut elements = vec![
            Element::Partial(PartialElement::InlineAnchorOpen(AttributeMap::new(), None)),
            table(TableType::Simple),
            foster,
        ];
        flatten_crossing_inline_containers(&mut elements);
        assert!(elements.iter().any(|element| matches!(
            element,
            Element::List { items, .. }
                if matches!(
                    items.first(),
                    Some(ListItem::Elements { elements, .. })
                        if matches!(elements.first(), Some(Element::Container(c)) if c.ctype() == ContainerType::Italics)
                )
        )));
    }

    #[test]
    fn post_list_helpers_cover_guards_and_tail_spaces() {
        let mut output = vec![paragraph(vec![text("tail")])];
        push_post_list_blank_break(&mut output);
        assert_eq!(output.len(), 1);

        let mut all_space = [Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![text(" "), text("\t")],
            AttributeMap::new(),
        )))];
        strip_crossed_close_tail_leading_space(
            test_container_mut(&mut all_space[0]).unwrap(),
        );

        let mut trimmed = [Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![text(" "), text(" x")],
            AttributeMap::new(),
        )))];
        strip_crossed_close_tail_leading_space(
            test_container_mut(&mut trimmed[0]).unwrap(),
        );
        let container = test_container(&trimmed[0]).unwrap();
        assert_eq!(container.elements(), &[text("x")]);

        assert!(!crossed_list_is_poisoned(&text("x")));
    }

    #[test]
    fn color_tail_scope_helpers_descend_into_color_children() {
        fn colored(elements: Vec<Element<'static>>) -> Element<'static> {
            Element::Color(Box::new(ColorElement {
                color: cow!("red"),
                background: false,
                elements,
                attributes: AttributeMap::new(),
            }))
        }

        // amend_scope_tail recurses through a color tail to the matching
        // span container and appends the break inside it.
        let mut elements = vec![colored(vec![span_container(
            AttributeMap::new(),
            vec![text("x")],
        )])];
        let chain = [(ContainerType::Span, AttributeMap::new())];
        assert!(amend_scope_tail(&mut elements, &chain));
        assert_eq!(
            elements,
            [colored(vec![span_container(
                AttributeMap::new(),
                vec![text("x"), Element::LineBreak],
            )])]
        );

        // retain_tail_scope_container marks the identical span nested
        // inside a color tail.
        let mut elements = vec![colored(vec![span_container(
            AttributeMap::new(),
            Vec::new(),
        )])];
        assert!(retain_tail_scope_container(
            &mut elements,
            &span_wrapper(AttributeMap::new())
        ));

        // wrapper_elements_mut exposes the color children for mutation.
        let mut color = colored(vec![text("x")]);
        let children = wrapper_elements_mut(&mut color).expect("color children");
        children.push(text("y"));
        assert_eq!(children.len(), 2);
    }

    #[test]
    fn list_and_visibility_helpers_cover_subtree_branches() {
        let mut non_list = text("x");
        wrap_explicit_list_items(&mut non_list, ContainerType::Bold);
        assert_eq!(non_list, text("x"));

        assert!(post_list_subtree_has_content(&[
            list(vec![], true),
            paragraph(vec![list(vec![], true), text("content")]),
        ]));
        assert!(!list_items_close_inline_scope(&text("x")));

        assert!(!element_has_visible_content(&Element::Color(Box::new(
            ColorElement {
                color: cow!("red"),
                background: false,
                elements: Vec::new(),
                attributes: AttributeMap::new(),
            }
        ))));
        assert!(element_has_visible_content(&Element::Anchor {
            target: None,
            attributes: AttributeMap::new(),
            elements: Box::new(vec![text("x")]),
        }));
        assert!(!element_has_visible_content(&Element::Anchor {
            target: None,
            attributes: AttributeMap::new(),
            elements: Box::new(Vec::new()),
        }));
        assert!(element_has_visible_content(&Element::WikidotBlockFrame(
            Box::new(WikidotBlockFrameElement {
                attributes: AttributeMap::new(),
                children: vec![text("frame")],
                collapsible_link: None,
                omit_close: false,
                outer_close_eof: false,
            })
        )));
        assert!(element_has_visible_content(&Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::SubList {
                element: Box::new(text("sublist")),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }));
        assert!(!element_has_visible_content(&Element::Collapsible(
            Box::new(CollapsibleElement {
                elements: Vec::new(),
                unfolded_tail_start: None,
                wikidot_label_spans: Vec::new(),
                wikidot_bottom_label_spans: None,
                wikidot_block_open_elements: Vec::new(),
                attributes: AttributeMap::new(),
                start_open: false,
                show_text: None,
                hide_text: None,
                show_top: false,
                show_bottom: false,
            })
        )));
    }

    #[test]
    fn subtree_break_and_pending_tail_helpers_cover_break_shapes() {
        assert!(subtree_has_break(&span_container(
            AttributeMap::new(),
            vec![span_container(
                AttributeMap::new(),
                vec![Element::LineBreak]
            )],
        )));
        assert!(!pending_is_attached_bold_tail(&[]));
        assert!(chunk_has_blank_break(&[Element::LineBreaks(
            std::num::NonZeroU32::new(2).unwrap()
        )]));
        assert!(chunk_has_blank_break(&[
            Element::LineBreak,
            Element::LineBreak
        ]));
        assert!(!chunk_has_blank_break(&[Element::LineBreak]));

        let size_open = Element::Partial(PartialElement::InlineSizeOpen(Box::new((
            cow!("font-size: 100%;"),
            cow!(""),
            None,
        ))));
        let size_close = Element::Partial(PartialElement::InlineSizeClose(Box::new(
            cow!("[[/size]]"),
        )));
        assert!(label_scope_straddles_list(&[
            size_open,
            list(vec![], true),
            size_close
        ]));
        assert!(formed_chunk_wraps(&text("x")));
    }

    #[test]
    fn small_lowering_helpers_cover_guards_and_wrappers() {
        assert!(matches!(
            element_wrapper_tag(&Element::Color(Box::new(ColorElement {
                color: cow!("red"),
                background: false,
                elements: Vec::new(),
                attributes: AttributeMap::new(),
            }))),
            Some(InlineTag::Span)
        ));
        let mut plain = text("x");
        assert!(wrapper_elements_mut(&mut plain).is_none());

        let mut other = text("x");
        top_up_closed_copy_breaks(&mut other, 2);
        let mut span = span_container(
            AttributeMap::new(),
            vec![Element::LineBreaks(std::num::NonZeroU32::new(1).unwrap())],
        );
        top_up_closed_copy_breaks(&mut span, 2);
        let container = test_container(&span).unwrap();
        assert_eq!(container.elements().len(), 2);

        let mut elements = vec![text(" ")];
        trim_one_trailing_text_space(&mut elements);
        assert!(elements.is_empty());
        let mut kept = vec![text("a ")];
        trim_one_trailing_text_space(&mut kept);
        assert_eq!(kept, vec![text("a")]);

        let mut output = Vec::new();
        let mut run = vec![text("x")];
        let mut active = ActiveScopes::default();
        let mut merge = RunMergeState::default();
        let mut run_has_content = false;
        flush_close_run(
            &mut output,
            &mut run,
            &mut active,
            &mut merge,
            &mut run_has_content,
        );
        assert_eq!(output, vec![text("x")]);

        let mut active = ActiveScopes::default();
        active.push(ScopeKind::Span, span_wrapper(AttributeMap::new()), false);
        active.scopes[0].content.has_content = true;
        active.wrap_suppression = ScopeWrapSuppression::BeforeOrdinal(0);
        let mut output = Vec::new();
        let mut run = vec![text("x")];
        let mut merge = RunMergeState::default();
        flush_run(&mut output, &mut run, &mut active, &mut merge);
        assert_eq!(output.len(), 1);

        let mut output = Vec::new();
        let mut run = Vec::new();
        let mut active = ActiveScopes::default();
        let mut merge = RunMergeState::default();
        hoist_span_leading_space(false, &mut output, &mut run, &mut active, &mut merge);
        active.push(ScopeKind::Span, span_wrapper(AttributeMap::new()), false);
        active.scopes[0].content.has_content = true;
        active.push(ScopeKind::Span, span_wrapper(AttributeMap::new()), false);
        let mut output = vec![text("a")];
        hoist_span_leading_space(false, &mut output, &mut run, &mut active, &mut merge);
        assert_eq!(output.len(), 2);
    }

    #[test]
    fn unknown_module_error_block_name_returns_on_invalid_shapes() {
        let mut class = AttributeMap::new();
        class.insert("class", Cow::Borrowed("error-block"));
        let invalid_shape = Element::Container(Box::new(Container::new(
            ContainerType::Div,
            vec![text("only")],
            class.clone(),
        )));
        assert_eq!(unknown_module_error_block_name(&invalid_shape), None);

        let link = Element::Link {
            ltype: LinkType::Direct,
            link: Box::new(LinkLocation::Url(cow!("bad"))),
            label: Box::new(LinkLabel::Text(cow!("label"))),
            target: None,
        };
        let wrong_text = Element::Container(Box::new(Container::new(
            ContainerType::Div,
            vec![
                text("[[module "),
                Element::Container(Box::new(Container::new(
                    ContainerType::Italics,
                    vec![text("name")],
                    AttributeMap::new(),
                ))),
                text("]] No such module, please "),
                link,
                text(" and fix this page."),
            ],
            class.clone(),
        )));
        assert_eq!(unknown_module_error_block_name(&wrong_text), None);

        let no_name_text = Element::Container(Box::new(Container::new(
            ContainerType::Div,
            vec![
                text("[[module "),
                Element::Container(Box::new(Container::new(
                    ContainerType::Italics,
                    Vec::new(),
                    AttributeMap::new(),
                ))),
                text("]] No such module, please "),
                Element::Link {
                    ltype: LinkType::Direct,
                    link: Box::new(LinkLocation::Url(cow!(
                        "https://www.wikidot.com/doc:modules"
                    ))),
                    label: Box::new(LinkLabel::Text(cow!("label"))),
                    target: None,
                },
                text(" and fix this page."),
            ],
            class,
        )));
        assert_eq!(unknown_module_error_block_name(&no_name_text), None);
    }

    #[test]
    fn subtree_and_visitor_helpers_cover_include_and_partial_branches() {
        let include = Element::Include(Box::new(IncludeElement {
            paragraph_safe: true,
            variables: VariableMap::new(),
            location: PageRef::page_only("target"),
            elements: vec![text("||")],
        }));
        assert!(subtree_contains_row_suffix(&paragraph(vec![
            include.clone()
        ])));

        let wrapper = span_wrapper(AttributeMap::new());
        assert!(tree_contains_wrapper(
            &[paragraph(vec![span_container(
                AttributeMap::new(),
                vec![text("nested")]
            )])],
            &wrapper
        ));
        assert!(!tree_contains_wrapper(&[], &wrapper));

        let mut seen = 0usize;
        visit_children(&include, &mut |children| seen += children.len());
        let partial_item =
            Element::Partial(PartialElement::ListItem(ListItem::SubList {
                element: Box::new(paragraph(vec![text("child")])),
            }));
        visit_children(&partial_item, &mut |children| seen += children.len());
        let partial_tab = Element::Partial(PartialElement::Tab(Box::new(Tab {
            label: cow!("tab"),
            elements: vec![text("tab")],
            wikidot_label_spans: Vec::new(),
            wikidot_row_cut: None,
        })));
        visit_children(&partial_tab, &mut |children| seen += children.len());
        let partial_ruby =
            Element::Partial(PartialElement::RubyText(Box::new(RubyText {
                attributes: AttributeMap::new(),
                elements: vec![text("ruby")],
            })));
        visit_children(&partial_ruby, &mut |children| seen += children.len());
        assert!(seen >= 4);

        let mut include_mut = include;
        visit_children_mut(&mut include_mut, &mut |children| {
            children.push(text("added"));
        });

        let mut partial_item_mut = partial_item;
        visit_children_mut(&mut partial_item_mut, &mut |children| {
            children.push(text("sub-added"));
        });

        let mut partial_tab_mut = partial_tab;
        visit_children_mut(&mut partial_tab_mut, &mut |children| {
            children.push(text("tab-added"));
        });

        let mut partial_ruby_mut = partial_ruby;
        visit_children_mut(&mut partial_ruby_mut, &mut |children| {
            children.push(text("ruby-added"));
        });

        let mut plain = text("x");
        visit_children_mut_inner(&mut plain, &mut |_| {});
    }

    #[test]
    fn materialize_frame_blank_tails_skips_paragraph_without_list() {
        let mut children = vec![paragraph(vec![Element::Partial(
            PartialElement::InlineSpanClose(Box::new(cow!("[[/span]]"))),
        )])];
        materialize_frame_blank_tails(&mut children);
        assert_eq!(children.len(), 1);
    }

    #[test]
    fn heading_reopen_and_scope_wrapper_kind_helpers_cover_variants() {
        let heading = HeadingReopen {
            level: HeadingLevel::One,
            id: Some(cow!("anchor")),
            label_empty: false,
            label_had_trailing_space: false,
        };
        let reopened = reopen_heading_container(vec![text("label")], &heading);
        let container = test_container(&reopened).unwrap();
        assert_eq!(
            container.attributes().get().get("id").map(|id| id.as_ref()),
            Some("anchor")
        );

        assert!(matches!(
            scope_kind_of_wrapper(&ScopeWrapper::Container {
                ctype: ContainerType::Size,
                attributes: AttributeMap::new(),
            }),
            ScopeKind::Size
        ));
        assert!(matches!(
            scope_kind_of_wrapper(&span_wrapper(AttributeMap::new())),
            ScopeKind::Span
        ));
        assert!(matches!(
            scope_kind_of_wrapper(&ScopeWrapper::Color {
                color: cow!("red"),
                background: false,
            }),
            ScopeKind::Color
        ));
        assert!(matches!(
            scope_kind_of_wrapper(&ScopeWrapper::Anchor {
                attributes: AttributeMap::new(),
                target: None,
            }),
            ScopeKind::Anchor
        ));

        let color = Element::Color(Box::new(ColorElement {
            color: cow!("red"),
            background: false,
            elements: vec![text("inner")],
            attributes: AttributeMap::new(),
        }));
        assert!(subtree_children(&color).is_some());

        let wrapper = span_wrapper(AttributeMap::new());
        let wrapped = wrapper.wrap(Vec::new());
        assert!(scope_wrapper_is_empty(&wrapped));
        assert!(!scope_wrapper_is_empty(&text("x")));
    }

    #[test]
    fn lower_children_reopen_heading_sets_wrap_suppression() {
        let mut attributes = AttributeMap::new();
        attributes.insert(
            crate::tree::WIKIDOT_HEADING_REOPEN_MARKER,
            Cow::Borrowed(""),
        );
        let mut element = Element::Container(Box::new(Container::new(
            ContainerType::Header(Heading {
                level: HeadingLevel::One,
                has_toc: false,
            }),
            vec![text("label")],
            attributes,
        )));
        let valid = BTreeSet::new();
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        let mut trim_next_break = false;
        assert!(lower_children(
            &mut element,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            false,
            &mut None,
        ));
    }
}

#[cfg(test)]
mod targeted_inline_scope_more_tests {
    use super::*;
    use crate::tree::{HeadingLevel, ListType, WikidotBlockCloseKind};

    fn text(value: &'static str) -> Element<'static> {
        Element::Text(Cow::Borrowed(value))
    }

    fn list(items: Vec<ListItem<'static>>, explicit: bool) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            items: Box::new(items),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: explicit,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }
    }

    fn item(elements: Vec<Element<'static>>) -> ListItem<'static> {
        ListItem::Elements {
            elements: Box::new(elements),
            attributes: AttributeMap::new(),
        }
    }

    fn paragraph(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            elements,
            AttributeMap::new(),
        )))
    }

    fn span_container(
        attributes: AttributeMap<'static>,
        elements: Vec<Element<'static>>,
    ) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Span,
            elements,
            attributes,
        )))
    }

    fn heading(
        level: HeadingLevel,
        elements: Vec<Element<'static>>,
        attributes: AttributeMap<'static>,
    ) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Header(Heading {
                level,
                has_toc: false,
            }),
            elements,
            attributes,
        )))
    }

    fn frame(head: usize, children: Vec<Element<'static>>) -> WikidotFrameBuild<'static> {
        WikidotFrameBuild {
            head,
            attributes: AttributeMap::new(),
            children,
            scored_div: false,
            link: None,
            outer_close_eof: false,
        }
    }

    #[test]
    fn frame_assembly_push_and_finish_cover_reopen_and_orphan_space() {
        let mut assembly = WikidotFrameAssembly::new(true, false);
        assembly.orphan_scored_div_space = true;
        assembly.push(text("||suffix"));
        assert_eq!(assembly.output[0], text(" "));
        assert_eq!(assembly.output[1], text("||suffix"));

        let mut no_reopen = WikidotFrameAssembly::new(true, false);
        no_reopen.force_close_wikidot_reopen();

        let state = || WikidotReopenState {
            start_depth: 0,
            head: 1,
            heading: HeadingReopen {
                level: HeadingLevel::One,
                id: Some(cow!("heading")),
                label_empty: false,
                label_had_trailing_space: false,
            },
        };
        let mut output_reopen = WikidotFrameAssembly::new(true, false);
        output_reopen.reopen = Some(state());
        output_reopen.heading_frame = Some(WikidotHeadingFrame {
            attributes: AttributeMap::new(),
            children: vec![text("heading")],
        });
        output_reopen.force_close_wikidot_reopen();
        assert_eq!(output_reopen.output.len(), 1);

        let mut stack_reopen = WikidotFrameAssembly::new(true, false);
        stack_reopen.reopen = Some(state());
        stack_reopen.heading_frame = Some(WikidotHeadingFrame {
            attributes: AttributeMap::new(),
            children: vec![text("heading")],
        });
        stack_reopen.stack.push(frame(0, Vec::new()));
        stack_reopen.reopen = Some(WikidotReopenState {
            start_depth: 1,
            head: 1,
            heading: HeadingReopen {
                level: HeadingLevel::One,
                id: Some(cow!("heading")),
                label_empty: false,
                label_had_trailing_space: false,
            },
        });
        stack_reopen.force_close_wikidot_reopen();
        assert_eq!(stack_reopen.stack.len(), 1);
        let WikidotFrameBuild { children, .. } = &stack_reopen.stack[0];
        assert_eq!(children.len(), 1);

        let mut finishing_output = WikidotFrameAssembly::new(true, false);
        finishing_output.reopen = Some(state());
        finishing_output.heading_frame = Some(WikidotHeadingFrame {
            attributes: AttributeMap::new(),
            children: vec![text("heading")],
        });
        assert_eq!(finishing_output.finish().len(), 1);

        let mut finishing_stack = WikidotFrameAssembly::new(true, false);
        finishing_stack.reopen = Some(WikidotReopenState {
            start_depth: 0,
            head: 1,
            heading: HeadingReopen {
                level: HeadingLevel::One,
                id: None,
                label_empty: false,
                label_had_trailing_space: false,
            },
        });
        finishing_stack.heading_frame = Some(WikidotHeadingFrame {
            attributes: AttributeMap::new(),
            children: vec![text("heading")],
        });
        finishing_stack.stack.push(frame(0, Vec::new()));
        assert_eq!(finishing_stack.finish().len(), 1);
    }

    #[test]
    fn frame_assembly_close_kinds_cover_collapsible_and_div_tails() {
        let mut div_assembly = WikidotFrameAssembly::new(true, false);
        let mut frame_attributes = AttributeMap::new();
        frame_attributes
            .insert("class", Cow::Borrowed("collapsible-block-unfolded-link"));
        div_assembly
            .output
            .push(Element::WikidotBlockFrame(Box::new(
                crate::tree::WikidotBlockFrameElement {
                    attributes: frame_attributes,
                    children: Vec::new(),
                    collapsible_link: None,
                    omit_close: false,
                    outer_close_eof: false,
                },
            )));
        div_assembly.output.push(Element::LineBreak);
        div_assembly.close_kind(WikidotBlockCloseKind::Div {
            head: 1,
            scored: false,
            keep_trailing_break: false,
            trailing_raw: WikidotTrailingRawShape::Other,
            pipe_suffix_spaced: false,
            joins_line_rule: false,
        });
        assert_eq!(div_assembly.output.len(), 1);

        let mut crossed = WikidotFrameAssembly::new(true, false);
        crossed.stack.push(frame(1, Vec::new()));
        crossed.stack.push(frame(2, Vec::new()));
        crossed.stack.push(frame(3, Vec::new()));
        crossed.collapsible_closes.insert(
            1,
            WikidotCollapsibleClose {
                show_bottom: true,
                hide_text: Some(cow!("hide")),
            },
        );
        crossed.close_kind(WikidotBlockCloseKind::CollapsibleCrossedBottom {
            head: 1,
            hide_text: Some(Box::new(cow!("hide"))),
        });
        assert_eq!(crossed.output.len(), 1);

        let mut collapsible = WikidotFrameAssembly::new(true, false);
        collapsible.output.push(Element::LineBreak);
        collapsible.forced_collapsible_closes.insert(1);
        collapsible.collapsible_closes.insert(
            1,
            WikidotCollapsibleClose {
                show_bottom: true,
                hide_text: Some(cow!("hide")),
            },
        );
        collapsible.close_kind(WikidotBlockCloseKind::Collapsible { head: 1 });
        assert_eq!(collapsible.output.len(), 1);
        let frame = test_frame(&collapsible.output[0]).unwrap();
        let link = frame.collapsible_link.as_ref().expect("collapsible link");
        assert_eq!(link.spans.len(), 1);
    }

    #[test]
    fn frame_assembly_rewrites_escaping_closers_and_tabviews() {
        let mut assembly = WikidotFrameAssembly::new(true, false);
        assembly.stack.push(frame(1, Vec::new()));
        assembly.collapsible_closes.insert(
            1,
            WikidotCollapsibleClose {
                show_bottom: true,
                hide_text: Some(cow!("hide")),
            },
        );
        let mut elements = vec![Element::Partial(PartialElement::WikidotBlockClose(
            WikidotBlockCloseKind::Collapsible { head: 1 },
        ))];
        let mut closers = Vec::new();
        assembly.rewrite_elements_escaping_closers(&mut elements, &mut closers);
        assert_eq!(closers, vec![(1, true)]);
        assert!(matches!(
            &elements[0],
            Element::Partial(PartialElement::WikidotBlockClose(
                WikidotBlockCloseKind::CollapsibleCrossedBottom { head: 1, .. }
            ))
        ));

        let mut nested = vec![Element::TabView(vec![TabViewItem::Content(vec![
            Element::Partial(PartialElement::WikidotBlockClose(
                WikidotBlockCloseKind::Note { head: 1 },
            )),
        ])])];
        let mut nested_closers = Vec::new();
        assembly.rewrite_elements_escaping_closers(&mut nested, &mut nested_closers);
        assert_eq!(nested_closers, vec![(1, false)]);

        let mut tab_items = vec![TabViewItem::Content(vec![Element::Partial(
            PartialElement::WikidotBlockClose(WikidotBlockCloseKind::Note { head: 1 }),
        )])];
        assembly.push_tabview(&mut tab_items);
        assert!(tab_items.is_empty());
        assert_eq!(assembly.output.len(), 1);
    }

    #[test]
    fn frame_assembly_stray_divs_and_paragraph_unwrap_cover_guards() {
        let mut empty = WikidotFrameAssembly::new(true, false);
        empty.force_close_stray_divs(1);
        assert!(empty.output.is_empty());

        let mut stray = WikidotFrameAssembly::new(true, false);
        stray
            .stack
            .push(frame(1, vec![text("body"), Element::LineBreak]));
        stray.force_close_stray_divs(1);
        assert_eq!(stray.output.len(), 1);

        let mut unwrap = WikidotFrameAssembly::new(true, false);
        unwrap.output.push(paragraph(vec![Element::LineBreak]));
        assert!(!unwrap.unwrap_paragraph_before_close(WikidotTrailingRawShape::Other));
        assert_eq!(unwrap.output.len(), 1);

        let mut unwrapped = WikidotFrameAssembly::new(true, false);
        unwrapped.output.push(paragraph(vec![text("inline")]));
        assert!(!unwrapped.unwrap_paragraph_before_close(WikidotTrailingRawShape::Other));
        assert_eq!(unwrapped.output, vec![text("inline")]);
    }

    #[test]
    fn outer_close_eof_breaks_cover_list_return_and_break_count() {
        let mut with_second_list = vec![
            span_container(AttributeMap::new(), vec![text("[[/div]]")]),
            Element::HorizontalRule,
            list(Vec::new(), true),
        ];
        fix_outer_close_eof_breaks(&mut with_second_list, false);
        assert_eq!(with_second_list.len(), 3);

        let mut line_breaks = vec![span_container(
            AttributeMap::new(),
            vec![
                text("[[/div]]"),
                Element::LineBreaks(std::num::NonZeroU32::new(1).unwrap()),
            ],
        )];
        fix_outer_close_eof_breaks(&mut line_breaks, false);
        let container = test_container(&line_breaks[0]).unwrap();
        assert_eq!(container.elements().len(), 2);
    }

    #[test]
    fn barrier_heading_and_span_rendering_helpers_cover_subtrees() {
        let mut barrier_attributes = AttributeMap::new();
        barrier_attributes.insert(
            crate::tree::WIKIDOT_HEADING_BARRIER_MARKER,
            Cow::Borrowed(""),
        );
        let barrier = heading(HeadingLevel::One, vec![text("label")], barrier_attributes);
        let plain_heading =
            heading(HeadingLevel::One, vec![text("plain")], AttributeMap::new());
        assert!(
            find_barrier_heading(&[plain_heading.clone(), barrier.clone()]).is_some()
        );
        assert!(find_barrier_heading(std::slice::from_ref(&plain_heading)).is_none());

        let sublist_item = |element: Element<'static>| ListItem::SubList {
            element: Box::new(element),
        };
        let nested = list(
            vec![sublist_item(text("not-heading")), sublist_item(barrier)],
            true,
        );
        assert!(find_barrier_heading(&[nested]).is_some());

        assert!(subtree_has_span_rendered(&[paragraph(vec![
            span_container(AttributeMap::new(), Vec::new(),)
        ])]));
        assert!(!subtree_has_span_rendered(&[paragraph(vec![text(
            "plain"
        )])]));
    }

    #[test]
    fn restyle_and_dissolve_helpers_cover_sublist_and_span_layouts() {
        let mut attributes = AttributeMap::new();
        attributes.insert("style", Cow::Borrowed("font-size: 120%;"));
        let mut elements = vec![
            span_container(AttributeMap::new(), vec![text("styled")]),
            Element::List {
                ltype: ListType::Bullet,
                items: Box::new(vec![
                    item(vec![span_container(
                        AttributeMap::new(),
                        vec![text("item")],
                    )]),
                    ListItem::SubList {
                        element: Box::new(span_container(
                            AttributeMap::new(),
                            vec![text("sublist")],
                        )),
                    },
                ]),
                attributes: AttributeMap::new(),
                wikidot_explicit_block: true,
                wikidot_unclosed: false,
                wikidot_marker_head_spawn: false,
            },
        ];
        restyle_span_children(&mut elements, &attributes);
        let styled_span = test_container(&elements[0]).unwrap();
        assert_eq!(styled_span.ctype(), ContainerType::Size);
        let items = test_list_items(&elements[1]).unwrap();
        let elements = test_item_elements(&items[0]).unwrap();
        let item_span = test_container(&elements[0]).unwrap();
        assert_eq!(item_span.ctype(), ContainerType::Size);

        let mut children = vec![text("plain")];
        dissolve_post_heading_wrapper_spans(&mut children);
        assert_eq!(children.len(), 1);

        let mut out = Vec::new();
        dissolve_post_heading_wrapper_element(
            Element::Container(Box::new(Container::new(
                ContainerType::Bold,
                vec![text("bold")],
                AttributeMap::new(),
            ))),
            &mut out,
        );
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn wrapper_tail_and_dissolution_helpers_cover_span_and_list_cases() {
        let mut tail = vec![
            text("[[/div]]"),
            Element::LineBreaks(std::num::NonZeroU32::new(1).unwrap()),
        ];
        push_wrapper_tail_breaks(&mut tail);
        assert_eq!(tail.len(), 3);

        let mut blank_follower = vec![
            span_container(
                AttributeMap::new(),
                vec![text("[[/div]]"), Element::LineBreak, text(" ")],
            ),
            paragraph(vec![text("after")]),
            text("content"),
        ];
        dissolve_post_list_segments(&mut blank_follower, 0, false);
        assert_eq!(blank_follower.len(), 3);

        let mut outer_scope = vec![
            span_container(
                AttributeMap::new(),
                vec![text("[[/div]]"), Element::LineBreak],
            ),
            text("after"),
        ];
        dissolve_post_list_segments(&mut outer_scope, 0, true);
        assert_eq!(outer_scope.len(), 2);
        let closer = test_container(&outer_scope[0]).unwrap();
        assert_eq!(closer.elements(), &[text("[[/div]]"), Element::LineBreak]);

        let dissolved_empty =
            dissolve_element(span_container(AttributeMap::new(), vec![text(" ")]));
        assert!(dissolved_empty.is_empty());
        let dissolved_list = dissolve_element(list(
            vec![item(vec![span_container(
                AttributeMap::new(),
                vec![text("inner")],
            )])],
            true,
        ));
        assert_eq!(dissolved_list.len(), 1);
    }

    #[test]
    fn dissolve_span_children_and_list_items_cover_nested_paragraphs_and_sublists() {
        let mut elements = vec![
            span_container(AttributeMap::new(), vec![text("span")]),
            paragraph(vec![span_container(
                AttributeMap::new(),
                vec![text("para")],
            )]),
            list(
                vec![item(vec![span_container(
                    AttributeMap::new(),
                    vec![text("list")],
                )])],
                true,
            ),
            text("other"),
        ];
        dissolve_span_children(&mut elements);
        assert_eq!(elements.len(), 4);
        let paragraph = test_container(&elements[1]).unwrap();
        assert_eq!(paragraph.elements(), &[text("para")]);

        let mut items = vec![ListItem::SubList {
            element: Box::new(span_container(AttributeMap::new(), vec![text("inner")])),
        }];
        dissolve_list_items(&mut items);
        let element = test_item_subelement(&items[0]).unwrap();
        assert_eq!(element, &text("inner"));
    }

    #[test]
    fn post_list_segment_accessors_cover_anchor_and_other_variants() {
        let mut wrapped_anchor = Element::Anchor {
            target: None,
            attributes: AttributeMap::new(),
            elements: Box::new(vec![span_container(
                AttributeMap::new(),
                vec![text("inside")],
            )]),
        };
        assert!(post_list_segment_elements_mut(&mut wrapped_anchor).is_some());

        let mut empty_anchor = Element::Anchor {
            target: None,
            attributes: AttributeMap::new(),
            elements: Box::new(Vec::new()),
        };
        assert!(post_list_segment_elements_mut(&mut empty_anchor).is_none());
        let mut plain = text("plain");
        assert!(post_list_segment_elements_mut(&mut plain).is_none());
    }

    #[test]
    fn form_wikidot_frame_paragraphs_flushes_text_runs() {
        let mut children = vec![text("a"), text("b")];
        form_wikidot_frame_paragraphs(&mut children);
        assert_eq!(children.len(), 1);
        let paragraph = test_container(&children[0]).unwrap();
        assert_eq!(paragraph.ctype(), ContainerType::Paragraph);
        assert_eq!(paragraph.elements(), &[text("a"), text("b")]);
    }

    #[test]
    fn split_scored_span_blank_line_list_items_covers_tail_splits() {
        let mut marker_attributes = AttributeMap::new();
        marker_attributes.insert(WIKIDOT_LIST_ITEM_BLANK_LINE_MARKER, Cow::Borrowed(""));
        let mut items = vec![ListItem::Elements {
            attributes: marker_attributes.clone(),
            elements: Box::new(vec![
                text("prefix"),
                Element::LineBreak,
                text("a"),
                text("b"),
            ]),
        }];
        split_scored_span_blank_line_list_items(&mut items, true, false);
        let elements = test_item_elements(&items[0]).unwrap();
        assert!(elements.iter().any(|element| matches!(
            element,
            Element::Container(container) if container.ctype() == ContainerType::Paragraph
        )));

        let mut span_paragraph_items = vec![ListItem::Elements {
            attributes: marker_attributes,
            elements: Box::new(vec![paragraph(vec![
                Element::Partial(PartialElement::InlineSpanOpen(
                    AttributeMap::new(),
                    Box::new(cow!("")),
                    false,
                )),
                Element::LineBreak,
                text("tail"),
            ])]),
        }];
        split_scored_span_blank_line_list_items(&mut span_paragraph_items, false, false);
        let elements = test_item_elements(&span_paragraph_items[0]).unwrap();
        assert!(elements.len() >= 2);

        let mut sublist_items = vec![ListItem::SubList {
            element: Box::new(list(Vec::new(), true)),
        }];
        split_scored_span_blank_line_list_items(&mut sublist_items, false, false);
        let mut plain_sublist_items = vec![ListItem::SubList {
            element: Box::new(text("plain")),
        }];
        split_scored_span_blank_line_list_items(&mut plain_sublist_items, false, false);
    }

    #[test]
    fn trim_explicit_list_middle_breaks_recurses_into_sublists() {
        let mut items = vec![ListItem::SubList {
            element: Box::new(list(Vec::new(), true)),
        }];
        trim_explicit_list_middle_paragraph_span_breaks(&mut items);
        let mut plain_items = vec![ListItem::SubList {
            element: Box::new(text("plain")),
        }];
        trim_explicit_list_middle_paragraph_span_breaks(&mut plain_items);
    }
}

#[cfg(test)]
mod targeted_inline_scope_edge_tests {
    use super::*;
    use crate::tree::{
        Alignment, FootnoteRef, HeadingLevel, ImageElement, ImageSource, ListType,
    };

    fn text(value: &'static str) -> Element<'static> {
        Element::Text(Cow::Borrowed(value))
    }

    fn list(items: Vec<ListItem<'static>>, explicit: bool) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            items: Box::new(items),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: explicit,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }
    }

    fn item(elements: Vec<Element<'static>>) -> ListItem<'static> {
        ListItem::Elements {
            elements: Box::new(elements),
            attributes: AttributeMap::new(),
        }
    }

    fn paragraph(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            elements,
            AttributeMap::new(),
        )))
    }

    fn span_container(
        attributes: AttributeMap<'static>,
        elements: Vec<Element<'static>>,
    ) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Span,
            elements,
            attributes,
        )))
    }

    #[test]
    fn break_helpers_cover_counting_units_and_chain_guards() {
        let elements = vec![
            text("x"),
            Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap()),
            Element::LineBreak,
        ];
        assert_eq!(count_trailing_breaks(&elements), 3);

        let color = Element::Color(Box::new(ColorElement {
            color: cow!("red"),
            background: false,
            elements: vec![Element::LineBreak],
            attributes: AttributeMap::new(),
        }));
        assert!(deep_tail_is_break_unit(&color, &[]));
        let anchor = Element::Anchor {
            target: None,
            attributes: AttributeMap::new(),
            elements: Box::new(vec![Element::LineBreak]),
        };
        assert!(deep_tail_is_break_unit(&anchor, &[]));

        assert!(
            scope_break_unit_chain(&paragraph(vec![
                Element::LineBreak,
                Element::LineBreak
            ]))
            .is_none()
        );
        assert!(
            scope_break_unit_chain(&span_container(
                AttributeMap::new(),
                vec![Element::LineBreak, Element::LineBreak],
            ))
            .is_none()
        );
        assert!(
            scope_break_unit_chain(&span_container(
                AttributeMap::new(),
                vec![Element::LineBreak],
            ))
            .is_some()
        );

        let _ = elements;
    }

    #[test]
    fn fold_scope_break_unit_merges_into_previous_paragraph() {
        let span_attrs = AttributeMap::new();
        let mut output = vec![
            paragraph(vec![text("prefix")]),
            Element::Container(Box::new(Container::new(
                ContainerType::Bold,
                vec![span_container(span_attrs.clone(), vec![Element::LineBreak])],
                AttributeMap::new(),
            ))),
        ];
        let mut sequence = vec![span_container(span_attrs, vec![Element::LineBreak])];
        fold_scope_break_unit(&mut output, &mut sequence);
        assert!(sequence.is_empty());
        assert_eq!(output.len(), 1);
        let paragraph = test_container(&output[0]).unwrap();
        assert_eq!(paragraph.elements().len(), 2);
    }

    #[test]
    fn loose_tail_and_scope_break_helpers_cover_anchor_and_unknown_arms() {
        let anchor = Element::Anchor {
            target: None,
            attributes: AttributeMap::new(),
            elements: Box::new(vec![text(" ")]),
        };
        assert!(loose_tail_ends_with_whitespace_or_break(&[anchor]));
        assert!(!loose_tail_ends_with_whitespace_or_break(&[
            Element::HorizontalRule
        ]));

        let mut active = ActiveScopes::default();
        active.push(
            ScopeKind::Span,
            ScopeWrapper::Container {
                ctype: ContainerType::Span,
                attributes: AttributeMap::new(),
            },
            false,
        );
        let mut sequence = vec![text("value")];
        append_loose_breaks_for_active_scopes(&active, &mut sequence);
        assert_eq!(sequence.len(), 2);
        assert!(matches!(
            sequence.last(),
            Some(Element::Container(container))
                if container.ctype() == ContainerType::Span
        ));
    }

    #[test]
    fn emit_align_led_loose_opener_breaks_marks_active_scope() {
        let mut output = vec![
            Element::Container(Box::new(Container::new(
                ContainerType::Align(Alignment::Left),
                Vec::new(),
                AttributeMap::new(),
            ))),
            Element::LineBreak,
        ];
        let mut source = vec![paragraph(Vec::new())].into_iter().peekable();
        let mut run = Vec::new();
        let mut active = ActiveScopes::default();
        active.push(
            ScopeKind::Span,
            ScopeWrapper::Container {
                ctype: ContainerType::Span,
                attributes: AttributeMap::new(),
            },
            false,
        );
        emit_align_led_loose_opener_breaks(&output, &mut source, &mut run, &mut active);
        assert_eq!(run.len(), 2);
        assert!(active.scopes[0].loose.content_breaks_used);
        output.clear();
    }

    #[test]
    fn flush_root_pending_covers_span_scan_and_crossed_marker_head() {
        let mut output = Vec::new();
        let mut group = None;
        let mut pending = vec![
            Element::Partial(PartialElement::InlineSpanOpen(
                AttributeMap::new(),
                Box::new(cow!("")),
                false,
            )),
            Element::Partial(PartialElement::InlineSpanOpen(
                {
                    let mut attributes = AttributeMap::new();
                    attributes.insert("data-ftml-score-span", Cow::Borrowed(""));
                    attributes
                },
                Box::new(cow!("")),
                false,
            )),
            Element::Partial(PartialElement::InlineSpanClose(Box::new(cow!(
                "[[/span]]"
            )))),
        ];
        let valid = BTreeSet::new();
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        let mut trim_next_break = false;
        let mut bib = None;
        flush_root_pending(
            &mut output,
            &mut group,
            &mut pending,
            RootFlushState {
                valid: &valid,
                ordinal: &mut ordinal,
                active: &mut active,
                trim_next_break: &mut trim_next_break,
                bib: &mut bib,
            },
            None,
            false,
        );

        let mut output = Vec::new();
        let mut group = None;
        let mut pending =
            vec![span_container(AttributeMap::new(), vec![text("content")])];
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        let mut trim_next_break = false;
        let mut bib = None;
        flush_root_pending(
            &mut output,
            &mut group,
            &mut pending,
            RootFlushState {
                valid: &valid,
                ordinal: &mut ordinal,
                active: &mut active,
                trim_next_break: &mut trim_next_break,
                bib: &mut bib,
            },
            None,
            false,
        );

        let align_item = item(vec![Element::Container(Box::new(Container::new(
            ContainerType::Align(Alignment::Left),
            Vec::new(),
            AttributeMap::new(),
        )))]);
        let next_list = list(vec![align_item], true);
        let mut output = Vec::new();
        let mut group = None;
        let mut pending = vec![text("**")];
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        let mut trim_next_break = false;
        let mut bib = None;
        flush_root_pending(
            &mut output,
            &mut group,
            &mut pending,
            RootFlushState {
                valid: &valid,
                ordinal: &mut ordinal,
                active: &mut active,
                trim_next_break: &mut trim_next_break,
                bib: &mut bib,
            },
            Some(&next_list),
            false,
        );
    }

    #[test]
    fn append_and_tail_helpers_cover_text_tails_and_paragraphs() {
        let mut colored = vec![Element::Color(Box::new(ColorElement {
            color: cow!("red"),
            background: false,
            elements: vec![Element::LineBreak],
            attributes: AttributeMap::new(),
        }))];
        assert!(strip_leading_line_break(&mut colored));

        let mut output = vec![paragraph(vec![text("tail")])];
        let mut sequence = vec![text("next")];
        append_root_sequence(&mut output, &mut sequence, true);
        assert_eq!(output.len(), 2);

        let color_tail = Element::Color(Box::new(ColorElement {
            color: cow!("red"),
            background: false,
            elements: vec![text("a")],
            attributes: AttributeMap::new(),
        }));
        let color_next = Element::Color(Box::new(ColorElement {
            color: cow!("red"),
            background: false,
            elements: Vec::new(),
            attributes: AttributeMap::new(),
        }));
        assert!(!paragraph_scope_tail_continues(&color_tail, &color_next));

        let mut previous = text("not a paragraph");
        join_scope_chunk_into_paragraph(&mut previous, text("next"));
        assert_eq!(previous, text("not a paragraph"));

        let mut span =
            span_container(AttributeMap::new(), vec![text("inner"), text(" ")]);
        trim_prelist_scope_tail_space(&mut span);
        let container = test_container(&span).unwrap();
        assert_eq!(container.elements(), &[text("inner")]);

        let mut plain = text("plain");
        assert!(!paragraph_tail_scope_sibling_merge(
            &mut plain,
            text("next")
        ));
        let mut empty_paragraph = paragraph(Vec::new());
        assert!(!paragraph_tail_scope_sibling_merge(
            &mut empty_paragraph,
            text("next")
        ));

        let mut deep_paragraph =
            Container::new(ContainerType::Paragraph, Vec::new(), AttributeMap::new());
        paragraph_tail_deep_scope_sibling_merge(&mut deep_paragraph, text("next"));
        assert_eq!(deep_paragraph.elements(), &[text("next")]);
    }

    #[test]
    fn leading_space_and_inline_open_close_helpers_cover_edge_branches() {
        let mut state = SequenceLoweringState::new(0, false);
        let mut active = ActiveScopes::default();
        let mut space_only = text("   ");
        assert!(move_leading_space_out_of_scope(
            &mut state,
            &mut active,
            &mut space_only
        ));
        let mut leading = text("  content");
        assert!(!move_leading_space_out_of_scope(
            &mut state,
            &mut active,
            &mut leading
        ));
        assert_eq!(leading, text("content"));

        let mut state = SequenceLoweringState::new(0, false);
        let mut source = Vec::new().into_iter().peekable();
        let valid = BTreeSet::from([0]);
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        let mut trim_next_break = false;
        let mut attributes = AttributeMap::new();
        attributes.insert(WIKIDOT_LITERAL_NESTED_ANCHOR_ATTRIBUTE, cow!("literal"));
        lower_inline_anchor_open(
            &mut state,
            &mut source,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            attributes,
            None,
        );
        assert_eq!(state.run.len(), 1);

        let mut state = SequenceLoweringState::new(0, false);
        state.output.push(Element::Anchor {
            target: None,
            attributes: AttributeMap::new(),
            elements: Box::new(Vec::new()),
        });
        state.run.push(text(" "));
        let mut source = Vec::new().into_iter().peekable();
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        let mut attributes = AttributeMap::new();
        attributes.insert(WIKIDOT_SCORE_ANCHOR_ATTRIBUTE, Cow::Borrowed(""));
        attributes.insert(
            WIKIDOT_SCORE_ANCHOR_AFTER_ANCHOR_BREAK_ATTRIBUTE,
            Cow::Borrowed(""),
        );
        lower_inline_anchor_open(
            &mut state,
            &mut source,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            attributes,
            None,
        );
        assert!(active.has_anchor_scope());

        let mut state = SequenceLoweringState::new(0, false);
        state.run = vec![text("keep  "), text("   "), Element::LineBreak];
        let mut source = Vec::new().into_iter().peekable();
        let mut ordinal = 0;
        let mut active = ActiveScopes {
            nested_scored_inner_anchor_closers: 1,
            ..Default::default()
        };
        lower_inline_anchor_close(
            &mut state,
            &mut source,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            false,
            false,
            false,
            cow!("[[/a]]"),
        );
        assert_eq!(state.output, vec![text("keep")]);

        let mut state = SequenceLoweringState::new(0, false);
        let footnote_source = vec![Element::Footnote(FootnoteRef::new(0))]
            .into_iter()
            .peekable();
        let mut source = footnote_source;
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        state.output = vec![text("**"), text(" ")];
        lower_inline_anchor_close(
            &mut state,
            &mut source,
            &BTreeSet::new(),
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            false,
            false,
            false,
            cow!("[[/a]]"),
        );

        let mut state = SequenceLoweringState::new(0, false);
        let mut source = vec![text("  trimmed")].into_iter().peekable();
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        active.push(
            ScopeKind::Anchor,
            ScopeWrapper::Anchor {
                attributes: AttributeMap::new(),
                target: None,
            },
            true,
        );
        active.scopes[0].lifecycle.state = ScopeMaterialization::Pending;
        lower_inline_anchor_close(
            &mut state,
            &mut source,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            false,
            true,
            false,
            cow!("[[/a]]"),
        );
        assert!(matches!(source.peek(), Some(Element::Text(t)) if t == "trimmed"));

        let mut state = SequenceLoweringState::new(0, false);
        let mut source = vec![text("   ")].into_iter().peekable();
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        active.push(
            ScopeKind::Anchor,
            ScopeWrapper::Anchor {
                attributes: AttributeMap::new(),
                target: None,
            },
            true,
        );
        active.scopes[0].lifecycle.state = ScopeMaterialization::Pending;
        lower_inline_anchor_close(
            &mut state,
            &mut source,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            false,
            true,
            false,
            cow!("[[/a]]"),
        );
        assert!(source.peek().is_none());

        let mut state = SequenceLoweringState::new(0, false);
        let mut source = Vec::new().into_iter().peekable();
        let mut ordinal = 0;
        let mut active = ActiveScopes {
            nested_scored_anchor_closers: 1,
            nested_scored_anchor_crossed_block: true,
            ..Default::default()
        };
        lower_inline_anchor_close(
            &mut state,
            &mut source,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            false,
            false,
            false,
            cow!("[[/a]]"),
        );
        assert!(!active.nested_scored_anchor_crossed_block);
    }

    #[test]
    fn inline_size_and_block_sequence_helpers_cover_guards() {
        let mut state = SequenceLoweringState::new(0, false);
        let mut source = Vec::new().into_iter().peekable();
        let valid = BTreeSet::from([0]);
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        lower_inline_size_open(
            &mut state,
            &mut source,
            &valid,
            &mut ordinal,
            &mut active,
            cow!("font-size: 120%;"),
            cow!(""),
            Some(2),
        );
        assert!(active.has_active_scope());

        let mut state = SequenceLoweringState::new(0, false);
        state.output.push(paragraph(Vec::new()));
        let mut source = vec![Element::Style(cow!("css"))].into_iter().peekable();
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        active.push(
            ScopeKind::Span,
            ScopeWrapper::Container {
                ctype: ContainerType::Span,
                attributes: AttributeMap::new(),
            },
            false,
        );
        let mut trim_next_break = false;
        lower_block_or_container_in_sequence(
            &mut state,
            &mut source,
            span_container(AttributeMap::new(), vec![Element::LineBreak]),
            &BTreeSet::new(),
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
            false,
            false,
            false,
        );
    }

    #[test]
    fn html_artifact_and_image_wrapper_helpers_cover_guards() {
        let mut active = ActiveScopes::default();
        active.push(
            ScopeKind::Span,
            ScopeWrapper::Color {
                color: cow!("red"),
                background: false,
            },
            false,
        );
        active.scopes[0].lifecycle.ever_materialized = true;
        assert!(wikidot_html_structural_scope_artifact(&active).is_none());

        let mut active = ActiveScopes::default();
        let mut attributes = AttributeMap::new();
        attributes.insert("id", cow!("a&\"<>"));
        attributes.insert("data-ftml-extra", Cow::Borrowed("ignored"));
        active.push(
            ScopeKind::Span,
            ScopeWrapper::Container {
                ctype: ContainerType::Span,
                attributes,
            },
            false,
        );
        active.scopes[0].lifecycle.ever_materialized = true;
        let artifact = wikidot_html_structural_scope_artifact(&active)
            .expect("materialized span should serialize");
        assert!(artifact.contains("&amp;"));
        assert!(artifact.contains("&quot;"));
        assert!(artifact.contains("&lt;"));
        assert!(artifact.contains("&gt;"));
        assert!(!artifact.contains("data-ftml-extra"));

        assert_eq!(wikidot_aligned_image_div(text("plain")), text("plain"));
        let image = Element::Image(Box::new(ImageElement {
            source: ImageSource::FirstAttachment { size: None },
            link: None,
            alignment: None,
            attributes: AttributeMap::new(),
            target: None,
        }));
        assert!(matches!(
            wikidot_aligned_image_div(image),
            Element::Image(_)
        ));
        let aligned = Element::Image(Box::new(ImageElement {
            source: ImageSource::FirstAttachment { size: None },
            link: None,
            alignment: Some(crate::tree::FloatAlignment {
                align: crate::tree::Alignment::Right,
                float: false,
                recognized: true,
            }),
            attributes: AttributeMap::new(),
            target: None,
        }));
        assert!(matches!(
            wikidot_aligned_image_div(aligned),
            Element::Container(_)
        ));
    }

    #[test]
    fn trailing_space_and_separator_helpers_cover_text_cleanup() {
        let mut separator = text("value ");
        strip_trailing_separators(&mut separator);
        assert_eq!(separator, text("value"));

        let mut spaces = vec![text("a "), text(" b")];
        merge_space_across_vanished(&mut spaces, 1);
        assert_eq!(spaces[1], text("b"));
        let mut single = vec![text("a "), text(" ")];
        merge_space_across_vanished(&mut single, 1);
        assert_eq!(single.len(), 1);

        let mut trailing_space = text("x");
        mark_preserve_trailing_space(&mut trailing_space);
        assert_eq!(trailing_space, text("x"));

        let mut residual = vec![text("[[/cell]]\r\r\n")];
        strip_trailing_space_from_vec_preserving_residual_newline(&mut residual);
        assert_eq!(residual, vec![text("[[/cell]]\r\n")]);

        let mut run = vec![text("a "), text(" ")];
        assert!(trim_run_trailing_space(&mut run));
        assert_eq!(run, vec![text("a")]);
        let mut non_space = vec![text("a")];
        assert!(!trim_run_trailing_space(&mut non_space));
    }

    #[test]
    fn vanish_and_space_helpers_cover_color_anchor_and_empty_tails() {
        let mut color = Element::Color(Box::new(ColorElement {
            color: cow!("red"),
            background: false,
            elements: vec![text(" ")],
            attributes: AttributeMap::new(),
        }));
        strip_vanish_run_tail(&mut color);
        let elements = test_color_elements(&color).unwrap();
        assert!(elements.is_empty());

        let mut anchor = Element::Anchor {
            target: None,
            attributes: AttributeMap::new(),
            elements: Box::new(vec![text(" ")]),
        };
        strip_vanish_run_tail(&mut anchor);
        let elements = test_anchor_elements(&anchor).unwrap();
        assert!(elements.is_empty());

        let mut empty = Vec::new();
        strip_scope_run_tail(&mut empty);
        let mut tail = vec![text(" ")];
        strip_scope_run_tail(&mut tail);
        assert!(tail.is_empty());

        let elements = vec![
            text("start"),
            Element::Color(Box::new(ColorElement {
                color: cow!("red"),
                background: false,
                elements: Vec::new(),
                attributes: AttributeMap::new(),
            })),
        ];
        assert!(vanished_scope_deletes_preceding_run(&elements, 0));
    }

    #[test]
    fn heading_barrier_helpers_cover_label_and_surviving_size_cases() {
        let valid = BTreeSet::new();
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        let mut trim_next_break = false;
        let mut container = Container::new(
            ContainerType::Header(Heading {
                level: HeadingLevel::One,
                has_toc: false,
            }),
            vec![text("plain")],
            AttributeMap::new(),
        );
        lower_wikidot_heading_barrier(
            &mut container,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            false,
            &mut None,
        );

        let valid = BTreeSet::from([0]);
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        active.push(
            ScopeKind::Size,
            ScopeWrapper::Container {
                ctype: ContainerType::Size,
                attributes: AttributeMap::new(),
            },
            false,
        );
        active.heading.next_is_reopen_collapsible = true;
        let label = Element::Container(Box::new(Container::new(
            ContainerType::HeadingLabel,
            vec![Element::Partial(PartialElement::InlineAnchorOpen(
                AttributeMap::new(),
                None,
            ))],
            AttributeMap::new(),
        )));
        let mut container = Container::new(
            ContainerType::Header(crate::tree::Heading {
                level: HeadingLevel::One,
                has_toc: false,
            }),
            vec![label],
            AttributeMap::new(),
        );
        let mut trim_next_break = false;
        lower_wikidot_heading_barrier(
            &mut container,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            false,
            &mut None,
        );

        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        let label = Element::Container(Box::new(Container::new(
            ContainerType::HeadingLabel,
            vec![Element::Anchor {
                target: None,
                attributes: AttributeMap::new(),
                elements: Box::new(vec![span_container(AttributeMap::new(), Vec::new())]),
            }],
            AttributeMap::new(),
        )));
        let mut container = Container::new(
            ContainerType::Header(crate::tree::Heading {
                level: HeadingLevel::One,
                has_toc: false,
            }),
            vec![label],
            AttributeMap::new(),
        );
        lower_wikidot_heading_barrier(
            &mut container,
            &BTreeSet::new(),
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            false,
            &mut None,
        );
        assert!(!container.elements().is_empty());
    }
}

#[cfg(test)]
mod targeted_inline_scope_helper_tests {
    use super::*;
    use crate::tree::{
        Alignment, DefinitionListItem, FootnoteRef, HeadingLevel, ListType,
        WikidotBlockFrameElement,
    };

    fn text(value: &'static str) -> Element<'static> {
        Element::Text(Cow::Borrowed(value))
    }

    fn list(items: Vec<ListItem<'static>>, explicit: bool) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            items: Box::new(items),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: explicit,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }
    }

    fn span_container(
        attributes: AttributeMap<'static>,
        elements: Vec<Element<'static>>,
    ) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Span,
            elements,
            attributes,
        )))
    }

    fn heading_container(ctype: ContainerType) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ctype,
            Vec::new(),
            AttributeMap::new(),
        )))
    }

    #[test]
    fn list_has_color_looks_into_nested_lists() {
        let color = Element::Color(Box::new(ColorElement {
            color: cow!("red"),
            background: false,
            elements: vec![text("a")],
            attributes: AttributeMap::new(),
        }));
        let item = |elements| ListItem::Elements {
            elements,
            attributes: AttributeMap::new(),
        };
        let nested = |elements| {
            list(
                vec![ListItem::SubList {
                    element: Box::new(list(vec![item(elements)], true)),
                }],
                true,
            )
        };
        assert!(list_has_color(&nested(Box::new(vec![color]))));
        assert!(!list_has_color(&nested(Box::new(vec![text("a")]))));
    }

    #[test]
    fn merge_frame_prelist_chunks_wraps_leading_format_run() {
        let mut attributes = AttributeMap::new();
        attributes.insert(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER, Cow::Borrowed(""));
        let scoped = Element::Container(Box::new(Container::new(
            ContainerType::Bold,
            vec![text("format")],
            attributes,
        )));
        let mut children = vec![text("lead"), scoped, list(Vec::new(), true)];
        merge_frame_prelist_chunks(&mut children);
        assert_eq!(children.len(), 2);
        let first = test_container(&children[0]).unwrap();
        assert_eq!(first.ctype(), ContainerType::Paragraph);
    }

    #[test]
    fn tabview_helpers_cover_wrapper_lookup_and_edge_segments() {
        let mut active = ActiveScopes::default();
        active.push(
            ScopeKind::Color,
            ScopeWrapper::Color {
                color: cow!("red"),
                background: false,
            },
            false,
        );
        active.push(
            ScopeKind::Span,
            ScopeWrapper::Color {
                color: cow!("blue"),
                background: false,
            },
            false,
        );
        active.push(
            ScopeKind::Span,
            ScopeWrapper::Container {
                ctype: ContainerType::Span,
                attributes: AttributeMap::new(),
            },
            false,
        );
        let last = active.active_tail.unwrap();
        active.frame_entry = Some(vec![0, 1, last]);
        assert!(tabview_frame_wrapper(&active).is_some());

        let mut active = ActiveScopes::default();
        active.push(
            ScopeKind::Span,
            ScopeWrapper::Container {
                ctype: ContainerType::Span,
                attributes: AttributeMap::new(),
            },
            false,
        );
        let last = active.active_tail.unwrap();
        active.frame_entry = Some(vec![last]);
        assert!(tabview_frame_wrapper(&active).is_some());

        let mut output = vec![Element::Container(Box::new(Container::new(
            ContainerType::Div,
            Vec::new(),
            AttributeMap::new(),
        )))];
        emit_tabview_lead_segment(&mut output, &active);
        assert!(output.iter().any(|element| matches!(
            element,
            Element::Container(container)
                if container.ctype() == ContainerType::Span
        )));
        let mut list_output = vec![Element::List {
            ltype: ListType::Bullet,
            items: Box::new(Vec::new()),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }];
        emit_tabview_lead_segment(&mut list_output, &active);
        let mut frame_output = vec![Element::WikidotBlockFrame(Box::new(
            WikidotBlockFrameElement {
                attributes: AttributeMap::new(),
                children: Vec::new(),
                collapsible_link: None,
                omit_close: false,
                outer_close_eof: false,
            },
        ))];
        emit_tabview_lead_segment(&mut frame_output, &active);

        let mut trail_output = Vec::new();
        let header = heading_container(ContainerType::Header(Heading {
            level: HeadingLevel::One,
            has_toc: false,
        }));
        emit_tabview_trail_segment(&mut trail_output, Some(&header), &active);
        assert_eq!(trail_output.len(), 1);
        let mut list_trail = Vec::new();
        let next_list = list(Vec::new(), true);
        emit_tabview_trail_segment(&mut list_trail, Some(&next_list), &active);
        let trailing = test_container(&list_trail[0]).unwrap();
        assert_eq!(trailing.elements(), &[Element::LineBreak]);
    }

    #[test]
    fn merge_and_scope_helpers_cover_default_and_retain_arms() {
        let mut output = vec![text(" ")];
        assert!(!run_merges_across_separator(&output, &text("x")));
        output.push(text("x"));
        assert!(!scope_sibling_merge(&mut output[0], text("next")));

        let mut span = Container::new(ContainerType::Span, Vec::new(), {
            let mut attributes = AttributeMap::new();
            attributes.insert("class", Cow::Borrowed("retain"));
            attributes
        });
        span.set_internal_flag(WikidotInternalFlags::RETAIN_EMPTY_SPAN);
        let retain = Element::Container(Box::new(span));
        let retain_second = retain.clone();
        let mut elements = vec![
            span_container(AttributeMap::new(), vec![Element::LineBreak]),
            Element::DefinitionList(Vec::new()),
            span_container(AttributeMap::new(), vec![Element::LineBreak]),
            retain,
            retain_second,
        ];
        suppress_wikidot_colon_definition_empty_span_retains(&mut elements);
        assert_eq!(elements.len(), 3);
    }

    #[test]
    fn drop_empty_scopes_trims_definition_list_whitespace() {
        let mut elements = vec![Element::DefinitionList(vec![DefinitionListItem {
            key_string: cow!("key"),
            key_elements: vec![text("key  ")],
            value_elements: vec![text("  value")],
        }])];
        drop_empty_inline_scopes_inner(&mut elements, false);
        let items = test_definition_list_items(&elements[0]).unwrap();
        assert_eq!(items[0].key_elements, vec![text("key")]);
        assert_eq!(items[0].value_elements, vec![text("value")]);
    }

    #[test]
    fn lower_sequence_handles_footnote_marker_and_color_partials() {
        let mut elements = vec![
            text("**"),
            Element::LineBreak,
            Element::Footnote(FootnoteRef::new(0)),
        ];
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        let mut trim_next_break = false;
        lower_sequence(
            &mut elements,
            &BTreeSet::new(),
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
            LowerSeqFlags {
                root_structural_boundary: false,
                segment: false,
                bare_root: false,
                after_collapsible: false,
                after_table: false,
                after_closed_block: false,
            },
        );

        let mut elements = vec![Element::Partial(PartialElement::InlineColorClose)];
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        let mut trim_next_break = false;
        lower_sequence(
            &mut elements,
            &BTreeSet::new(),
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
            LowerSeqFlags {
                root_structural_boundary: false,
                segment: false,
                bare_root: false,
                after_collapsible: false,
                after_table: false,
                after_closed_block: false,
            },
        );

        let mut elements = vec![Element::Partial(PartialElement::InlineColorOpen(
            Box::new(cow!("red")),
            false,
        ))];
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        let mut trim_next_break = false;
        lower_sequence(
            &mut elements,
            &BTreeSet::from([0]),
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
            LowerSeqFlags {
                root_structural_boundary: false,
                segment: false,
                bare_root: false,
                after_collapsible: false,
                after_table: false,
                after_closed_block: false,
            },
        );
        assert!(active.has_active_scope());
    }

    #[test]
    fn lower_sequence_trims_format_close_space_and_commits_stopped_anchor() {
        let mut elements = vec![
            Element::Partial(PartialElement::InlineFormatOpen(InlineFormatKind::Bold)),
            Element::Partial(PartialElement::InlineAnchorOpen(AttributeMap::new(), None)),
            Element::LineBreak,
            Element::Partial(PartialElement::InlineFormatClose(InlineFormatKind::Bold)),
            text(" tail"),
        ];
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        let mut trim_next_break = false;
        let effects = lower_sequence(
            &mut elements,
            &BTreeSet::from([0, 1, 2]),
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
            LowerSeqFlags {
                root_structural_boundary: false,
                segment: false,
                bare_root: false,
                after_collapsible: false,
                after_table: false,
                after_closed_block: false,
            },
        );
        let _ = effects;

        let stopped_attributes = {
            let mut attributes = AttributeMap::new();
            attributes.insert(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER, Cow::Borrowed(""));
            attributes
        };
        let stopped = Element::Color(Box::new(ColorElement {
            color: cow!("red"),
            background: false,
            elements: vec![Element::Partial(PartialElement::InlineAnchorClose(
                Box::new(cow!("[[/a]]")),
            ))],
            attributes: stopped_attributes,
        }));
        let mut elements = vec![stopped, Element::LineBreak];
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        active.push(
            ScopeKind::Anchor,
            ScopeWrapper::Anchor {
                attributes: AttributeMap::new(),
                target: None,
            },
            false,
        );
        let mut trim_next_break = false;
        lower_sequence(
            &mut elements,
            &BTreeSet::new(),
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
            LowerSeqFlags {
                root_structural_boundary: false,
                segment: false,
                bare_root: false,
                after_collapsible: false,
                after_table: false,
                after_closed_block: false,
            },
        );
    }

    #[test]
    fn lower_sequence_align_and_color_helpers_cover_scope_edges() {
        let mut active = ActiveScopes::default();
        active.push(
            ScopeKind::Anchor,
            ScopeWrapper::Anchor {
                attributes: AttributeMap::new(),
                target: None,
            },
            true,
        );
        let align = Element::Container(Box::new(Container::new(
            ContainerType::Align(Alignment::Left),
            vec![
                Element::Container(Box::new(Container::new(
                    ContainerType::Align(Alignment::Right),
                    Vec::new(),
                    AttributeMap::new(),
                ))),
                Element::LineBreak,
                Element::Anchor {
                    target: None,
                    attributes: AttributeMap::new(),
                    elements: Box::new(vec![text("anchor content")]),
                },
            ],
            AttributeMap::new(),
        )));
        let mut elements = vec![align];
        let mut ordinal = 0;
        let mut trim_next_break = false;
        lower_sequence(
            &mut elements,
            &BTreeSet::new(),
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
            LowerSeqFlags {
                root_structural_boundary: false,
                segment: false,
                bare_root: false,
                after_collapsible: false,
                after_table: false,
                after_closed_block: false,
            },
        );

        let color = Element::Color(Box::new(ColorElement {
            color: cow!("red"),
            background: false,
            elements: vec![Element::Partial(PartialElement::InlineSpanOpen(
                AttributeMap::new(),
                Box::new(cow!("")),
                false,
            ))],
            attributes: AttributeMap::new(),
        }));
        let mut elements = vec![color];
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        let mut trim_next_break = false;
        lower_sequence(
            &mut elements,
            &BTreeSet::new(),
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
            LowerSeqFlags {
                root_structural_boundary: false,
                segment: false,
                bare_root: false,
                after_collapsible: false,
                after_table: false,
                after_closed_block: false,
            },
        );
    }

    #[test]
    fn lower_self_contained_scope_helpers_cover_stolen_and_unlowered_paths() {
        let mut state = SequenceLoweringState::new(0, false);
        let mut source = Vec::new().into_iter().peekable();
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        let mut trim_next_break = false;
        let color = Element::Color(Box::new(ColorElement {
            color: cow!("red"),
            background: false,
            elements: Vec::new(),
            attributes: AttributeMap::new(),
        }));
        lower_self_contained_inline_scope_element(
            &mut state,
            &mut source,
            color,
            &BTreeSet::new(),
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
            false,
            false,
        );

        let mut state = SequenceLoweringState::new(0, false);
        let mut source = Vec::new().into_iter().peekable();
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        let color = Element::Color(Box::new(ColorElement {
            color: cow!("red"),
            background: false,
            elements: vec![
                Element::Partial(PartialElement::InlineAnchorOpen(
                    AttributeMap::new(),
                    None,
                )),
                Element::Partial(PartialElement::InlineColorOpen(
                    Box::new(cow!("blue")),
                    false,
                )),
            ],
            attributes: AttributeMap::new(),
        }));
        lower_self_contained_inline_scope_element(
            &mut state,
            &mut source,
            color,
            &BTreeSet::from([0, 1]),
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
            false,
            false,
        );
        assert!(active.has_active_scope());

        let mut state = SequenceLoweringState::new(0, false);
        let mut source = Vec::new().into_iter().peekable();
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        lower_self_contained_inline_scope_element(
            &mut state,
            &mut source,
            text("plain"),
            &BTreeSet::new(),
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
            false,
            false,
        );
        assert_eq!(state.output, vec![text("plain")]);
    }
}

#[cfg(test)]
fn test_container<'a, 't>(element: &'a Element<'t>) -> Option<&'a Container<'t>> {
    match element {
        Element::Container(container) => Some(container),
        _ => None,
    }
}

#[cfg(test)]
fn test_container_mut<'a, 't>(
    element: &'a mut Element<'t>,
) -> Option<&'a mut Container<'t>> {
    match element {
        Element::Container(container) => Some(container),
        _ => None,
    }
}

#[cfg(test)]
fn test_list_attributes<'a, 't>(
    element: &'a Element<'t>,
) -> Option<&'a AttributeMap<'t>> {
    match element {
        Element::List { attributes, .. } => Some(attributes),
        _ => None,
    }
}

#[cfg(test)]
fn test_list_attributes_mut<'a, 't>(
    element: &'a mut Element<'t>,
) -> Option<&'a mut AttributeMap<'t>> {
    match element {
        Element::List { attributes, .. } => Some(attributes),
        _ => None,
    }
}

#[cfg(test)]
fn test_list_items<'a, 't>(element: &'a Element<'t>) -> Option<&'a [ListItem<'t>]> {
    match element {
        Element::List { items, .. } => Some(items),
        _ => None,
    }
}

#[cfg(test)]
fn test_item_elements<'a, 't>(item: &'a ListItem<'t>) -> Option<&'a [Element<'t>]> {
    match item {
        ListItem::Elements { elements, .. } => Some(elements),
        _ => None,
    }
}

#[cfg(test)]
fn test_item_subelement<'a, 't>(item: &'a ListItem<'t>) -> Option<&'a Element<'t>> {
    match item {
        ListItem::SubList { element } => Some(element),
        _ => None,
    }
}

#[cfg(test)]
fn test_color_elements<'a, 't>(element: &'a Element<'t>) -> Option<&'a [Element<'t>]> {
    match element {
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            Some(elements)
        }
        _ => None,
    }
}

#[cfg(test)]
fn test_color_attributes<'a, 't>(
    element: &'a Element<'t>,
) -> Option<&'a AttributeMap<'t>> {
    match element {
        Element::Color(color) => {
            let ColorElement { attributes, .. } = color.as_ref();
            Some(attributes)
        }
        _ => None,
    }
}

#[cfg(test)]
fn test_anchor_elements<'a, 't>(element: &'a Element<'t>) -> Option<&'a [Element<'t>]> {
    match element {
        Element::Anchor { elements, .. } => Some(elements),
        _ => None,
    }
}

#[cfg(test)]
fn test_frame<'a, 't>(
    element: &'a Element<'t>,
) -> Option<&'a crate::tree::WikidotBlockFrameElement<'t>> {
    match element {
        Element::WikidotBlockFrame(frame) => Some(frame),
        _ => None,
    }
}

#[cfg(test)]
fn test_definition_list_items<'a, 't>(
    element: &'a Element<'t>,
) -> Option<&'a [crate::tree::DefinitionListItem<'t>]> {
    match element {
        Element::DefinitionList(items) => Some(items),
        _ => None,
    }
}

#[cfg(test)]
mod targeted_test_helper_checks {
    use super::*;
    use crate::tree::{ListType, WikidotBlockFrameElement};

    #[test]
    fn extraction_helpers_cover_present_and_absent_variants() {
        let plain = Element::Text(Cow::Borrowed("plain"));
        assert!(test_container(&plain).is_none());
        assert!(test_list_attributes(&plain).is_none());
        assert!(test_list_items(&plain).is_none());
        assert!(test_color_elements(&plain).is_none());
        assert!(test_color_attributes(&plain).is_none());
        assert!(test_anchor_elements(&plain).is_none());
        assert!(test_frame(&plain).is_none());
        assert!(test_definition_list_items(&plain).is_none());

        let mut plain_mut = plain.clone();
        assert!(test_container_mut(&mut plain_mut).is_none());
        assert!(test_list_attributes_mut(&mut plain_mut).is_none());

        let container = Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            Vec::new(),
            AttributeMap::new(),
        )));
        assert!(test_container(&container).is_some());
        let mut container_mut = container.clone();
        assert!(test_container_mut(&mut container_mut).is_some());

        let list = Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![
                ListItem::Elements {
                    attributes: AttributeMap::new(),
                    elements: Box::new(Vec::new()),
                },
                ListItem::SubList {
                    element: Box::new(plain.clone()),
                },
            ]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        };
        assert!(test_list_attributes(&list).is_some());
        assert!(test_list_items(&list).is_some());
        let mut list_mut = list.clone();
        assert!(test_list_attributes_mut(&mut list_mut).is_some());
        let items = test_list_items(&list).unwrap();
        assert!(test_item_elements(&items[0]).is_some());
        assert!(test_item_elements(&items[1]).is_none());
        assert!(test_item_subelement(&items[0]).is_none());
        assert!(test_item_subelement(&items[1]).is_some());

        let color = Element::Color(Box::new(ColorElement {
            color: Cow::Borrowed("red"),
            background: false,
            elements: Vec::new(),
            attributes: AttributeMap::new(),
        }));
        assert!(test_color_elements(&color).is_some());
        assert!(test_color_attributes(&color).is_some());

        let anchor = Element::Anchor {
            target: None,
            attributes: AttributeMap::new(),
            elements: Box::new(Vec::new()),
        };
        assert!(test_anchor_elements(&anchor).is_some());

        let frame = Element::WikidotBlockFrame(Box::new(WikidotBlockFrameElement {
            attributes: AttributeMap::new(),
            children: Vec::new(),
            collapsible_link: None,
            omit_close: false,
            outer_close_eof: false,
        }));
        assert!(test_frame(&frame).is_some());

        let definition_list = Element::DefinitionList(Vec::new());
        assert!(test_definition_list_items(&definition_list).is_some());
    }
}

#[cfg(test)]
mod targeted_inline_scope_residual_tests {
    use super::*;
    use crate::tree::{CodeBlock, HeadingLevel, ListType};

    fn text(value: &'static str) -> Element<'static> {
        Element::Text(Cow::Borrowed(value))
    }

    fn span_wrapper(attributes: AttributeMap<'static>) -> ScopeWrapper<'static> {
        ScopeWrapper::Container {
            ctype: ContainerType::Span,
            attributes,
        }
    }

    fn span_container(
        attributes: AttributeMap<'static>,
        elements: Vec<Element<'static>>,
    ) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Span,
            elements,
            attributes,
        )))
    }

    fn paragraph(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            elements,
            AttributeMap::new(),
        )))
    }

    fn list(items: Vec<ListItem<'static>>, explicit: bool) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            items: Box::new(items),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: explicit,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }
    }

    fn frame(head: usize, children: Vec<Element<'static>>) -> WikidotFrameBuild<'static> {
        WikidotFrameBuild {
            head,
            attributes: AttributeMap::new(),
            children,
            scored_div: false,
            link: None,
            outer_close_eof: false,
        }
    }

    fn root_state() -> RootSequenceState<'static> {
        RootSequenceState {
            output: Vec::new(),
            paragraph_group: None,
            previous_scored_close: false,
            bare_scored_span_close_after_list: false,
            trim_break_after_scored_anchor_div: false,
            previous_heading_collapsible_tail: false,
            previous_was_aligned_image: false,
            pending: Vec::new(),
            list_close_tail: None,
            understrike_list_close_tail: None,
            label_list_close_tail: None,
            scope_closed_in_last_list: false,
            stopped_tail_blank: false,
            span_blank_armed: false,
            has_footnotes: false,
        }
    }

    fn empty_evidence() -> PendingFlushEvidence {
        PendingFlushEvidence {
            pending_had_content: false,
            pending_has_no_scope_close: false,
            pending_trailing_blank: false,
            post_list_position: false,
            tail_scope_open: false,
            loose_split_paragraph: false,
            flushed: false,
        }
    }

    #[test]
    fn active_scope_kill_and_retire_cover_false_branches() {
        let mut active = ActiveScopes::default();
        active.push(ScopeKind::Span, span_wrapper(AttributeMap::new()), false);
        let first = active.active_tail.unwrap();
        active.push(ScopeKind::Span, span_wrapper(AttributeMap::new()), false);
        let second = active.active_tail.unwrap();
        active.kill_scope(first);
        active.kill_from(first);
        assert_eq!(active.active_tail, Some(second));

        let mut span_only = ActiveScopes::default();
        span_only.push(ScopeKind::Span, span_wrapper(AttributeMap::new()), false);
        let tail = span_only.active_tail;
        span_only.retire_size_scopes();
        assert_eq!(span_only.active_tail, tail);
    }

    #[test]
    fn repair_blockquote_crossing_without_leading_space_keeps_size() {
        let outer = Element::Container(Box::new(Container::new(
            ContainerType::Bold,
            vec![Element::LineBreak, Element::LineBreak],
            AttributeMap::new(),
        )));
        let mut elements = vec![outer, text("[["), text("x"), text("]]"), text("tail")];
        repair_wikidot_blockquote_crossed_malformed_block(&mut elements, true);
        assert_eq!(elements.len(), 5);
        let container = test_container(&elements[0]).unwrap();
        assert_eq!(container.elements(), &[Element::LineBreak]);
    }

    #[test]
    fn nonstopped_plain_list_item_is_kept() {
        let anchor = Element::Anchor {
            elements: Box::new(Vec::new()),
            attributes: AttributeMap::new(),
            target: None,
        };
        let mut segments = vec![list(
            vec![ListItem::Elements {
                elements: Box::new(vec![text("x"), anchor]),
                attributes: AttributeMap::new(),
            }],
            true,
        )];
        wrap_stopped_plain_items(&mut segments, ContainerType::Bold);
        assert!(matches!(
            &segments[0],
            Element::List { items, .. }
                if matches!(
                    &items[0],
                    ListItem::Elements { elements, .. }
                        if matches!(elements.first(), Some(Element::Text(t)) if t == "x")
                )
        ));
    }

    #[test]
    fn post_list_container_recursion_and_break_child_helpers() {
        assert!(post_list_subtree_has_content(&[paragraph(vec![
            list(Vec::new(), true),
            text("content"),
        ])]));

        let close = Element::Partial(PartialElement::WikidotBlockClose(
            WikidotBlockCloseKind::Div {
                head: 0,
                scored: false,
                keep_trailing_break: false,
                trailing_raw: WikidotTrailingRawShape::Other,
                pipe_suffix_spaced: false,
                joins_line_rule: false,
            },
        ));
        assert!(matches!(
            pre_list_flow_block(&close),
            Some(PreListFlowBlock::Other)
        ));
        assert!(!subtree_has_break(&span_container(
            AttributeMap::new(),
            vec![text("x")]
        )));
    }

    #[test]
    fn loose_opener_and_prelist_tail_helpers_cover_empty_paths() {
        let output = vec![
            Element::Container(Box::new(Container::new(
                ContainerType::Align(Alignment::Center),
                Vec::new(),
                AttributeMap::new(),
            ))),
            Element::LineBreak,
        ];
        let mut source = vec![paragraph(Vec::new())].into_iter().peekable();
        let mut run = Vec::new();
        let mut active = ActiveScopes::default();
        emit_align_led_loose_opener_breaks(&output, &mut source, &mut run, &mut active);
        assert_eq!(run.len(), 2);

        let mut empty = span_container(AttributeMap::new(), Vec::new());
        trim_prelist_scope_tail_space(&mut empty);
        let mut spaces = span_container(AttributeMap::new(), vec![text(" ")]);
        trim_prelist_scope_tail_space(&mut spaces);
        assert!(test_container(&spaces).unwrap().elements().is_empty());
    }

    #[test]
    fn collect_valid_pairs_skips_missing_bibliography() {
        let bibliographies = BibliographyList::default();
        let elements = vec![Element::BibliographyBlock {
            index: 0,
            title: None,
            hide: false,
        }];
        let mut ordinal = 0;
        let mut pending = PendingScopes::default();
        let mut valid = BTreeSet::new();
        collect_valid_pairs(
            &elements,
            &mut ordinal,
            &mut pending,
            &mut valid,
            Some(&bibliographies),
            false,
        );
        assert!(valid.is_empty());
    }

    #[test]
    fn span_close_barrier_without_wrapper_and_empty_literal_anchor() {
        let mut state = SequenceLoweringState::new(0, false);
        let mut source = Vec::<Element<'static>>::new().into_iter().peekable();
        let valid = BTreeSet::from([0]);
        let mut ordinal = 0;
        let mut active = ActiveScopes {
            wrap_suppression: ScopeWrapSuppression::BeforeOrdinal(0),
            ..Default::default()
        };
        let mut trim_next_break = false;
        lower_inline_span_close(
            &mut state,
            &mut source,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            cow!("[[/span]]"),
        );
        assert_eq!(ordinal, 1);

        let mut state = SequenceLoweringState::new(0, false);
        let mut source = Vec::<Element<'static>>::new().into_iter().peekable();
        let valid = BTreeSet::new();
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        let mut trim_next_break = false;
        let mut attributes = AttributeMap::new();
        attributes.insert(WIKIDOT_LITERAL_NESTED_ANCHOR_ATTRIBUTE, cow!(""));
        lower_inline_anchor_open(
            &mut state,
            &mut source,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            attributes,
            None,
        );
        assert_eq!(ordinal, 1);
        assert!(state.run.is_empty());
    }

    #[test]
    fn trailing_separator_list_helpers_and_heading_reopen_id_none() {
        let mut element = Element::LineBreak;
        strip_trailing_separators(&mut element);
        assert_eq!(element, Element::LineBreak);

        let mut items = vec![ListItem::SubList {
            element: Box::new(span_container(AttributeMap::new(), Vec::new())),
        }];
        dissolve_list_items(&mut items);
        assert!(matches!(
            &items[0],
            ListItem::SubList { element }
                if matches!(element.as_ref(), Element::Text(text) if text.is_empty())
        ));

        let heading = HeadingReopen {
            level: HeadingLevel::One,
            id: None,
            label_empty: false,
            label_had_trailing_space: false,
        };
        let reopened = reopen_heading_container(vec![text("label")], &heading);
        let container = test_container(&reopened).unwrap();
        assert!(container.attributes().get().get("id").is_none());
    }

    #[test]
    fn tabview_frame_wrapper_and_code_lead_segment_cover_false_paths() {
        let mut active = ActiveScopes::default();
        active.push(
            ScopeKind::Span,
            ScopeWrapper::Color {
                color: cow!("red"),
                background: false,
            },
            false,
        );
        let position = active.active_tail.unwrap();
        active.frame_entry = Some(vec![position]);
        assert!(tabview_frame_wrapper(&active).is_none());

        let code = Element::Code(Box::new(CodeBlock {
            contents: cow!("x"),
            language: None,
            name: None,
            show_lines: None,
            show_link: None,
            wikidot_block_open_elements: Vec::new(),
            wikidot_label_spans: Vec::new(),
            wikidot_code_format_wrappers: Vec::new(),
        }));
        let mut output = vec![code];
        let active = ActiveScopes::default();
        emit_tabview_lead_segment(&mut output, &active);
    }

    #[test]
    fn frame_assembly_orphan_space_closers_and_reopen_false_paths() {
        let mut orphan = WikidotFrameAssembly::new(true, false);
        orphan.orphan_scored_div_space = true;
        orphan.push(text("plain"));
        assert_eq!(orphan.output, vec![text("plain")]);

        let mut crossed = WikidotFrameAssembly::new(true, false);
        crossed.stack.push(frame(1, Vec::new()));
        crossed.stack.push(frame(2, Vec::new()));
        crossed.stack.push(frame(3, Vec::new()));
        crossed.close_kind(WikidotBlockCloseKind::CollapsibleCrossedBottom {
            head: 1,
            hide_text: None,
        });
        assert!(crossed.stack.is_empty());

        let mut escaping = WikidotFrameAssembly::new(true, false);
        escaping.stack.push(frame(1, Vec::new()));
        let mut elements = vec![Element::Partial(PartialElement::WikidotBlockClose(
            WikidotBlockCloseKind::Collapsible { head: 9 },
        ))];
        let mut closers = Vec::new();
        escaping.rewrite_elements_escaping_closers(&mut elements, &mut closers);
        assert!(closers.is_empty());

        let mut unmatched = WikidotFrameAssembly::new(true, false);
        unmatched.stack.push(frame(1, Vec::new()));
        let mut tab_items = vec![TabViewItem::Content(vec![Element::Partial(
            PartialElement::WikidotBlockClose(WikidotBlockCloseKind::Note { head: 9 }),
        )])];
        unmatched.push_tabview(&mut tab_items);
        assert!(tab_items.is_empty());
        assert_eq!(unmatched.stack.len(), 1);

        let mut empty_reopen = WikidotFrameAssembly::new(true, false);
        empty_reopen.reopen = Some(WikidotReopenState {
            start_depth: 0,
            head: 1,
            heading: HeadingReopen {
                level: HeadingLevel::One,
                id: None,
                label_empty: false,
                label_had_trailing_space: false,
            },
        });
        empty_reopen.heading_frame = Some(WikidotHeadingFrame {
            attributes: AttributeMap::new(),
            children: Vec::new(),
        });
        empty_reopen.force_close_wikidot_reopen();
        assert!(empty_reopen.output.is_empty());

        let mut reopen_shell = WikidotFrameAssembly::new(true, false);
        reopen_shell.open_shell(WikidotBlockShell::Collapsible {
            head: 1,
            data: Box::new(crate::tree::WikidotCollapsibleShellData {
                start_open: true,
                show_text: None,
                hide_text: None,
                show_top: true,
                show_bottom: true,
                reopen_heading: Some(HeadingReopen {
                    level: HeadingLevel::One,
                    id: None,
                    label_empty: false,
                    label_had_trailing_space: false,
                }),
            }),
            outer_close_eof: false,
        });
        let heading = reopen_shell.heading_frame.as_ref().unwrap();
        assert!(heading.attributes.get().get("id").is_none());
    }

    #[test]
    fn lower_sequence_color_invalid_and_align_anchor_false_branches() {
        let mut elements = vec![Element::Partial(PartialElement::InlineColorOpen(
            Box::new(cow!("red")),
            false,
        ))];
        let valid = BTreeSet::new();
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        let mut trim_next_break = false;
        lower_sequence(
            &mut elements,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
            LowerSeqFlags {
                root_structural_boundary: false,
                segment: false,
                bare_root: false,
                after_collapsible: false,
                after_table: false,
                after_closed_block: false,
            },
        );

        let mut elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Align(Alignment::Center),
            vec![text("x")],
            AttributeMap::new(),
        )))];
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        active.push(
            ScopeKind::Anchor,
            ScopeWrapper::Anchor {
                attributes: AttributeMap::new(),
                target: None,
            },
            true,
        );
        let mut trim_next_break = false;
        lower_sequence(
            &mut elements,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
            LowerSeqFlags {
                root_structural_boundary: false,
                segment: false,
                bare_root: false,
                after_collapsible: false,
                after_table: false,
                after_closed_block: false,
            },
        );
    }

    #[test]
    fn lower_sequence_pushed_inline_heading_wrapper_and_vanished_div_paths() {
        let valid = BTreeSet::new();
        let flags = || LowerSeqFlags {
            root_structural_boundary: false,
            segment: true,
            bare_root: false,
            after_collapsible: false,
            after_table: false,
            after_closed_block: false,
        };

        let mut elements = vec![span_container(AttributeMap::new(), vec![text("x")])];
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        active.istack.push(IstEntry::Inline {
            tag: InlineTag::Span,
            wrapper: span_wrapper(AttributeMap::new()),
        });
        let mut trim_next_break = false;
        lower_sequence(
            &mut elements,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
            flags(),
        );

        let mut elements = vec![paragraph(vec![text("x")])];
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        active.heading.wrapper_dying = true;
        let mut trim_next_break = false;
        lower_sequence(
            &mut elements,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
            flags(),
        );
        assert!(!active.heading.wrapper_dying);

        let mut elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Div,
            Vec::new(),
            AttributeMap::new(),
        )))];
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        let mut trim_next_break = false;
        lower_sequence(
            &mut elements,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
            flags(),
        );
    }

    #[test]
    fn heading_barrier_and_lower_children_branch_paths() {
        let mut container = Container::new(
            ContainerType::Header(Heading {
                level: HeadingLevel::One,
                has_toc: false,
            }),
            vec![Element::Container(Box::new(Container::new(
                ContainerType::HeadingLabel,
                vec![Element::Anchor {
                    elements: Box::new(vec![span_container(
                        AttributeMap::new(),
                        Vec::new(),
                    )]),
                    attributes: AttributeMap::new(),
                    target: None,
                }],
                AttributeMap::new(),
            )))],
            AttributeMap::new(),
        );
        let valid = BTreeSet::new();
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        let mut trim_next_break = false;
        lower_wikidot_heading_barrier(
            &mut container,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            false,
            &mut None,
        );
        assert!(!container.elements().is_empty());

        let mut reopen_attributes = AttributeMap::new();
        reopen_attributes.insert(
            crate::tree::WIKIDOT_HEADING_REOPEN_MARKER,
            Cow::Borrowed(""),
        );
        let mut heading = Element::Container(Box::new(Container::new(
            ContainerType::Header(Heading {
                level: HeadingLevel::One,
                has_toc: false,
            }),
            vec![text("label")],
            reopen_attributes,
        )));
        let mut ordinal = 0;
        let mut active = ActiveScopes {
            wrap_suppression: ScopeWrapSuppression::BeforeOrdinal(0),
            ..Default::default()
        };
        let mut trim_next_break = false;
        lower_children(
            &mut heading,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            false,
            &mut None,
        );

        let mut segment_heading = Element::Container(Box::new(Container::new(
            ContainerType::Header(Heading {
                level: HeadingLevel::One,
                has_toc: false,
            }),
            Vec::new(),
            AttributeMap::new(),
        )));
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        active.push(ScopeKind::Span, span_wrapper(AttributeMap::new()), false);
        let persisted = active.active_tail.unwrap();
        active.scopes[persisted].lifecycle.state = ScopeMaterialization::Pending;
        let mut trim_next_break = false;
        lower_children(
            &mut segment_heading,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            true,
            &mut None,
        );
    }

    #[test]
    fn subtree_row_suffix_and_wrapper_lookup_false_branches() {
        let tabs = Element::TabView(vec![
            TabViewItem::Content(vec![text("||")]),
            TabViewItem::Content(vec![text("x")]),
        ]);
        assert!(subtree_contains_row_suffix(&tabs));

        let wrapper = span_wrapper(AttributeMap::new());
        let probe = wrapper.wrap(Vec::new());
        assert!(!tree_contains_wrapper(
            &[Element::Anchor {
                elements: Box::new(vec![text("x")]),
                attributes: AttributeMap::new(),
                target: None,
            }],
            &span_wrapper(AttributeMap::new())
        ));
        assert!(same_scope_wrapper(&probe, &wrapper.wrap(Vec::new())));
    }

    #[test]
    fn root_paragraph_anchor_copies_and_dying_heading_wrapper() {
        let ev = empty_evidence();
        let valid = BTreeSet::new();
        let mut state = root_state();
        let mut container = Container::new(
            ContainerType::Paragraph,
            vec![text("body")],
            AttributeMap::new(),
        );
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        active.push(
            ScopeKind::Anchor,
            ScopeWrapper::Anchor {
                attributes: AttributeMap::new(),
                target: None,
            },
            true,
        );
        let mut trim_next_break = false;
        lower_root_paragraph_element(
            &mut state,
            &mut container,
            None,
            &ev,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
        );
        assert!(!state.output.is_empty());

        let mut state = root_state();
        let mut container = Container::new(
            ContainerType::Paragraph,
            vec![text("body")],
            AttributeMap::new(),
        );
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        active.heading.wrapper_dying = true;
        let mut trim_next_break = false;
        lower_root_paragraph_element(
            &mut state,
            &mut container,
            None,
            &ev,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
        );
        assert!(!active.heading.wrapper_dying);
    }

    #[test]
    fn lower_self_contained_table_and_anchor_close_branch_paths() {
        let mut state = SequenceLoweringState::new(0, false);
        let mut source = Vec::<Element<'static>>::new().into_iter().peekable();
        let valid = BTreeSet::new();
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        let mut trim_next_break = false;
        let table = Element::Table(Box::new(crate::tree::Table {
            table_type: TableType::Simple,
            attributes: AttributeMap::new(),
            rows: Vec::new(),
        }));
        lower_self_contained_inline_scope_element(
            &mut state,
            &mut source,
            table,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
            false,
            false,
        );
        assert!(!state.run.is_empty() || !state.output.is_empty());

        let mut state = SequenceLoweringState::new(0, false);
        let mut source = vec![text("x")].into_iter().peekable();
        let valid = BTreeSet::from([0]);
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        active.push(
            ScopeKind::Anchor,
            ScopeWrapper::Anchor {
                attributes: AttributeMap::new(),
                target: None,
            },
            true,
        );
        let anchor_pos = active.active_tail.unwrap();
        active.scopes[anchor_pos].lifecycle.state = ScopeMaterialization::Pending;
        let mut trim_next_break = false;
        lower_inline_anchor_close(
            &mut state,
            &mut source,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            false,
            true,
            false,
            cow!("[[/a]]"),
        );

        let mut state = SequenceLoweringState::new(0, false);
        let mut source = Vec::<Element<'static>>::new().into_iter().peekable();
        let valid = BTreeSet::from([0]);
        let mut ordinal = 0;
        let mut active = ActiveScopes {
            nested_scored_anchor_closers: 2,
            nested_scored_anchor_crossed_block: true,
            ..Default::default()
        };
        let mut trim_next_break = false;
        lower_inline_anchor_close(
            &mut state,
            &mut source,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            false,
            false,
            false,
            cow!("[[/a]]"),
        );
        assert_eq!(active.nested_scored_anchor_closers, 1);
    }

    #[test]
    fn root_paragraph_footnote_bibliography_and_id_span_paths() {
        let valid = BTreeSet::from([0]);
        let ev = empty_evidence();

        let mut state = root_state();
        state.has_footnotes = true;
        state.output.push(Element::FootnoteBlock {
            title: None,
            hide: false,
            wikidot_wrappers: Box::new(Vec::new()),
            wikidot_inline_suffix: true,
            wikidot_inline_prefix: false,
            wikidot_tail_attached: false,
            wikidot_head_attached: false,
        });
        state.output.push(Element::LineBreak);
        let mut attributes = AttributeMap::new();
        attributes.insert(WIKIDOT_SCORE_ANCHOR_ATTRIBUTE, Cow::Borrowed(""));
        let mut container = Container::new(
            ContainerType::Paragraph,
            vec![Element::Partial(PartialElement::InlineAnchorOpen(
                attributes, None,
            ))],
            AttributeMap::new(),
        );
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        let mut trim_next_break = false;
        lower_root_paragraph_element(
            &mut state,
            &mut container,
            None,
            &ev,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
        );
        assert_eq!(state.output.len(), 1);

        let mut state = root_state();
        state.previous_was_aligned_image = true;
        let mut id_attributes = AttributeMap::new();
        id_attributes.insert("id", cow!("target"));
        let mut active = ActiveScopes::default();
        active.push(
            ScopeKind::Span,
            ScopeWrapper::Container {
                ctype: ContainerType::Span,
                attributes: id_attributes,
            },
            false,
        );
        let outer = active.active_tail.unwrap();
        active.scopes[outer].lifecycle.state = ScopeMaterialization::Materialized;
        active.push(ScopeKind::Span, span_wrapper(AttributeMap::new()), false);
        let mut container = Container::new(
            ContainerType::Paragraph,
            vec![Element::Partial(PartialElement::InlineSpanClose(Box::new(
                cow!(""),
            )))],
            AttributeMap::new(),
        );
        let mut ordinal = 0;
        let valid = BTreeSet::from([0]);
        let mut trim_next_break = false;
        lower_root_paragraph_element(
            &mut state,
            &mut container,
            None,
            &ev,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
        );
        let group = state.paragraph_group.as_ref().unwrap();
        assert!(!group.elements.is_empty());

        let mut state = root_state();
        state.output.push(Element::FootnoteBlock {
            title: None,
            hide: false,
            wikidot_wrappers: Box::new(Vec::new()),
            wikidot_inline_suffix: false,
            wikidot_inline_prefix: false,
            wikidot_tail_attached: false,
            wikidot_head_attached: false,
        });
        let citation = Element::BibliographyBlock {
            index: 0,
            title: None,
            hide: false,
        };
        let mut attributes = AttributeMap::new();
        attributes.insert(WIKIDOT_SCORE_SPAN_UNWRAPPED_ATTRIBUTE, Cow::Borrowed(""));
        let mut container = Container::new(
            ContainerType::Paragraph,
            vec![
                Element::Partial(PartialElement::InlineSpanClose(Box::new(cow!("")))),
                Element::Anchor {
                    elements: Box::new(vec![Element::Partial(
                        PartialElement::WikidotEmptyInlineOwner,
                    )]),
                    attributes: AttributeMap::new(),
                    target: None,
                },
            ],
            AttributeMap::new(),
        );
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        let valid = BTreeSet::from([0]);
        active.push(
            ScopeKind::Span,
            ScopeWrapper::Container {
                ctype: ContainerType::Span,
                attributes: AttributeMap::new(),
            },
            true,
        );
        active.close_pairs.insert(0, 0);
        let mut trim_next_break = false;
        lower_root_paragraph_element(
            &mut state,
            &mut container,
            Some(&citation),
            &ev,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
        );
    }

    #[test]
    fn root_block_bare_span_close_and_stopped_anchor_commit_paths() {
        let mut state = root_state();
        state.output.push(list(Vec::new(), true));
        let valid = BTreeSet::new();
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        let mut trim_next_break = false;
        lower_root_block_element(
            &mut state,
            Element::Partial(PartialElement::InlineSpanClose(Box::new(cow!("")))),
            None,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
        );

        let mut attributes = AttributeMap::new();
        attributes.insert(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER, Cow::Borrowed(""));
        let stopped = Element::Container(Box::new(Container::new(
            ContainerType::Bold,
            vec![Element::Partial(PartialElement::InlineAnchorClose(
                Box::new(cow!("")),
            ))],
            attributes,
        )));
        let mut elements = vec![stopped, Element::LineBreak];
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        active.push(ScopeKind::Span, span_wrapper(AttributeMap::new()), false);
        let mut trim_next_break = false;
        lower_sequence(
            &mut elements,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
            LowerSeqFlags {
                root_structural_boundary: false,
                segment: false,
                bare_root: false,
                after_collapsible: false,
                after_table: false,
                after_closed_block: false,
            },
        );
    }
}

#[cfg(test)]
mod coverage_batch5_inline_scope_tests {
    use super::*;
    use crate::tree::HeadingLevel;

    fn text(value: &'static str) -> Element<'static> {
        Element::Text(Cow::Borrowed(value))
    }

    fn paragraph(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            elements,
            AttributeMap::new(),
        )))
    }

    fn span_wrapper(attributes: AttributeMap<'static>) -> ScopeWrapper<'static> {
        ScopeWrapper::Container {
            ctype: ContainerType::Span,
            attributes,
        }
    }

    fn root_state() -> RootSequenceState<'static> {
        RootSequenceState {
            output: Vec::new(),
            paragraph_group: None,
            previous_scored_close: false,
            bare_scored_span_close_after_list: false,
            trim_break_after_scored_anchor_div: false,
            previous_heading_collapsible_tail: false,
            previous_was_aligned_image: false,
            pending: Vec::new(),
            list_close_tail: None,
            understrike_list_close_tail: None,
            label_list_close_tail: None,
            scope_closed_in_last_list: false,
            stopped_tail_blank: false,
            span_blank_armed: false,
            has_footnotes: false,
        }
    }

    fn empty_evidence() -> PendingFlushEvidence {
        PendingFlushEvidence {
            pending_had_content: false,
            pending_has_no_scope_close: false,
            pending_trailing_blank: false,
            post_list_position: false,
            tail_scope_open: false,
            loose_split_paragraph: false,
            flushed: false,
        }
    }

    fn frame(head: usize, children: Vec<Element<'static>>) -> WikidotFrameBuild<'static> {
        WikidotFrameBuild {
            head,
            attributes: AttributeMap::new(),
            children,
            scored_div: false,
            link: None,
            outer_close_eof: false,
        }
    }

    fn span_sequence() -> Vec<Element<'static>> {
        vec![
            Element::Partial(PartialElement::InlineSpanOpen(
                AttributeMap::new(),
                Box::new(cow!("")),
                false,
            )),
            text("a"),
            text(" "),
            Element::Partial(PartialElement::InlineSpanClose(Box::new(cow!("")))),
        ]
    }

    #[test]
    fn root_paragraph_bibliography_kills_pending_scored_anchor() {
        let mut state = root_state();
        state.output.push(Element::FootnoteBlock {
            title: None,
            hide: false,
            wikidot_wrappers: Box::new(Vec::new()),
            wikidot_inline_suffix: false,
            wikidot_inline_prefix: false,
            wikidot_tail_attached: false,
            wikidot_head_attached: false,
        });
        let citation = Element::BibliographyBlock {
            index: 0,
            title: None,
            hide: false,
        };
        let mut container = Container::new(
            ContainerType::Paragraph,
            vec![Element::Partial(PartialElement::InlineSpanClose(Box::new(
                cow!(""),
            )))],
            AttributeMap::new(),
        );
        let valid = BTreeSet::from([0]);
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        active.push(
            ScopeKind::Anchor,
            ScopeWrapper::Anchor {
                attributes: AttributeMap::new(),
                target: None,
            },
            false,
        );
        let anchor = active.active_tail.unwrap();
        active.scopes[anchor].lifecycle.state = ScopeMaterialization::Pending;
        active.push(ScopeKind::Span, span_wrapper(AttributeMap::new()), true);
        active.close_pairs.insert(0, 0);
        let mut trim_next_break = false;
        lower_root_paragraph_element(
            &mut state,
            &mut container,
            Some(&citation),
            &empty_evidence(),
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
        );
        assert!(!active.has_anchor_scope());
    }

    #[test]
    fn root_paragraph_restores_aligned_image_id_span_group() {
        let mut state = root_state();
        state.previous_was_aligned_image = true;
        let mut id_attributes = AttributeMap::new();
        id_attributes.insert("id", cow!("target"));
        let mut active = ActiveScopes::default();
        active.push(ScopeKind::Span, span_wrapper(id_attributes), false);
        active.push(
            ScopeKind::Anchor,
            ScopeWrapper::Anchor {
                attributes: AttributeMap::new(),
                target: None,
            },
            false,
        );
        let anchor = active.active_tail.unwrap();
        active.scopes[anchor].lifecycle.state = ScopeMaterialization::Pending;
        let mut container = Container::new(
            ContainerType::Paragraph,
            vec![Element::Partial(PartialElement::InlineSpanClose(Box::new(
                cow!(""),
            )))],
            AttributeMap::new(),
        );
        let valid = BTreeSet::from([0]);
        let mut ordinal = 0;
        let mut trim_next_break = false;
        lower_root_paragraph_element(
            &mut state,
            &mut container,
            None,
            &empty_evidence(),
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
        );
        let group = state.paragraph_group.as_ref().unwrap();
        assert!(matches!(
            group.elements.as_slice(),
            [Element::Container(container)]
                if container.ctype() == ContainerType::Span
                    && container.attributes().get().get("id").is_some()
        ));
    }

    #[test]
    fn root_paragraph_restores_aligned_image_id_span_without_anchor_tail() {
        let mut state = root_state();
        state.previous_was_aligned_image = true;
        let mut id_attributes = AttributeMap::new();
        id_attributes.insert("id", cow!("target"));
        let mut active = ActiveScopes::default();
        active.push(ScopeKind::Span, span_wrapper(id_attributes), false);
        let mut container = Container::new(
            ContainerType::Paragraph,
            vec![Element::Partial(PartialElement::InlineSizeClose(Box::new(
                cow!(""),
            )))],
            AttributeMap::new(),
        );
        let valid = BTreeSet::from([0]);
        let mut ordinal = 0;
        let mut trim_next_break = false;
        lower_root_paragraph_element(
            &mut state,
            &mut container,
            None,
            &empty_evidence(),
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
        );
        let group = state.paragraph_group.as_ref().unwrap();
        assert!(matches!(
            group.elements.as_slice(),
            [Element::Container(container)]
                if container.ctype() == ContainerType::Span
                    && container.elements().is_empty()
                    && container.attributes().get().get("id").is_some()
        ));
    }

    #[test]
    fn root_sequence_scored_span_close_after_explicit_list_checks_active_scopes() {
        let mut elements = vec![
            Element::List {
                ltype: crate::tree::ListType::Bullet,
                items: Box::new(Vec::new()),
                attributes: AttributeMap::new(),
                wikidot_explicit_block: true,
                wikidot_unclosed: false,
                wikidot_marker_head_spawn: false,
            },
            Element::LineBreak,
            Element::Partial(PartialElement::InlineSpanClose(Box::new(cow!("")))),
            paragraph(vec![text("p")]),
        ];
        let valid = BTreeSet::new();
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        active.push(ScopeKind::Span, span_wrapper(AttributeMap::new()), false);
        active.push(ScopeKind::Span, span_wrapper(AttributeMap::new()), true);
        active.istack_push_inline(InlineTag::Span, span_wrapper(AttributeMap::new()));
        let mut trim_next_break = false;
        lower_root_sequence(
            &mut elements,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
        );
        assert!(matches!(
            elements.first(),
            Some(Element::List {
                wikidot_explicit_block: true,
                ..
            })
        ));
        assert!(active.has_active_scope());
    }

    #[test]
    fn root_block_anchor_list_blockquote_unwraps_paragraph() {
        let mut state = root_state();
        state.output.push(Element::DefinitionList(Vec::new()));
        let element = Element::Container(Box::new(Container::new(
            ContainerType::Blockquote,
            vec![
                Element::Anchor {
                    target: None,
                    attributes: AttributeMap::new(),
                    elements: Box::new(Vec::new()),
                },
                paragraph(vec![text("p")]),
            ],
            AttributeMap::new(),
        )));
        let valid = BTreeSet::new();
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        active.push(
            ScopeKind::Anchor,
            ScopeWrapper::Anchor {
                attributes: AttributeMap::new(),
                target: None,
            },
            true,
        );
        let anchor = active.active_tail.unwrap();
        active.scopes[anchor].lifecycle.state = ScopeMaterialization::Materialized;
        let mut trim_next_break = false;
        lower_root_block_element(
            &mut state,
            element,
            None,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
        );
        assert!(matches!(
            state.output.last(),
            Some(Element::Container(container))
                if container.ctype() == ContainerType::Paragraph
        ));
    }

    #[test]
    fn root_sequence_pending_anchor_close_after_footnote() {
        let mut elements = vec![
            Element::Anchor {
                target: None,
                attributes: AttributeMap::new(),
                elements: Box::new(Vec::new()),
            },
            Element::FootnoteBlock {
                title: None,
                hide: false,
                wikidot_wrappers: Box::new(Vec::new()),
                wikidot_inline_suffix: false,
                wikidot_inline_prefix: false,
                wikidot_tail_attached: false,
                wikidot_head_attached: false,
            },
            Element::Partial(PartialElement::InlineAnchorClose(Box::new(cow!("")))),
            Element::HorizontalRule,
        ];
        let valid = BTreeSet::new();
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        let mut trim_next_break = false;
        lower_root_sequence(
            &mut elements,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
        );
        assert!(elements.contains(&Element::HorizontalRule));
    }

    #[test]
    fn self_contained_scope_hoists_trailing_space_at_end() {
        let mut state = SequenceLoweringState::new(0, false);
        let mut source = Vec::<Element<'static>>::new().into_iter().peekable();
        let mut ordinal = 0;
        let mut active = ActiveScopes {
            hoist_trailing_space_at_end: true,
            ..Default::default()
        };
        let mut trim_next_break = false;
        let color = Element::Color(Box::new(ColorElement {
            color: cow!("red"),
            background: false,
            elements: span_sequence(),
            attributes: AttributeMap::new(),
        }));
        lower_self_contained_inline_scope_element(
            &mut state,
            &mut source,
            color,
            &BTreeSet::from([0, 1]),
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
            false,
            false,
        );
        assert!(active.hoisted_trailing_space_out);
    }

    #[test]
    fn align_under_scored_anchor_without_anchor_tail_is_kept() {
        let mut elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Align(Alignment::Left),
            vec![text("a"), Element::HorizontalRule],
            AttributeMap::new(),
        )))];
        let valid = BTreeSet::new();
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        active.push(
            ScopeKind::Anchor,
            ScopeWrapper::Anchor {
                attributes: AttributeMap::new(),
                target: None,
            },
            true,
        );
        let anchor = active.active_tail.unwrap();
        active.scopes[anchor].lifecycle.state = ScopeMaterialization::Pending;
        active.ensure_scope_in_istack(anchor);
        let mut trim_next_break = false;
        lower_sequence(
            &mut elements,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
            LowerSeqFlags {
                root_structural_boundary: false,
                segment: true,
                bare_root: false,
                after_collapsible: false,
                after_table: false,
                after_closed_block: false,
            },
        );
        assert!(active.has_anchor_scope());
        assert!(matches!(
            elements.as_slice(),
            [Element::Container(container)]
                if matches!(container.ctype(), ContainerType::Align(_))
                    && matches!(
                        container.elements(),
                        [Element::Anchor { .. }, Element::HorizontalRule]
                    )
        ));
    }

    #[test]
    fn block_pushed_inline_already_present_skips_retract() {
        let mut state = SequenceLoweringState::new(0, false);
        let mut source = Vec::<Element<'static>>::new().into_iter().peekable();
        let valid = BTreeSet::new();
        let mut ordinal = 0;
        let mut active = ActiveScopes::default();
        active.istack_push_inline(InlineTag::Span, span_wrapper(AttributeMap::new()));
        let mut trim_next_break = false;
        lower_block_or_container_in_sequence(
            &mut state,
            &mut source,
            Element::Container(Box::new(Container::new(
                ContainerType::Span,
                vec![text("x")],
                AttributeMap::new(),
            ))),
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
            false,
            false,
            true,
        );
        assert!(!state.output.is_empty());
    }

    #[test]
    fn block_child_hoists_trailing_space_without_follower() {
        let mut state = SequenceLoweringState::new(0, false);
        let mut source = Vec::<Element<'static>>::new().into_iter().peekable();
        let valid = BTreeSet::from([0, 1]);
        let mut ordinal = 0;
        let mut active = ActiveScopes {
            hoist_trailing_space_at_end: true,
            ..Default::default()
        };
        let mut trim_next_break = false;
        lower_block_or_container_in_sequence(
            &mut state,
            &mut source,
            Element::Container(Box::new(Container::new(
                ContainerType::Span,
                span_sequence(),
                AttributeMap::new(),
            ))),
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            &mut None,
            false,
            false,
            true,
        );
        assert!(active.hoisted_trailing_space_out);
    }

    #[test]
    fn tabview_frame_wrapper_skips_entry_mismatch() {
        let mut active = ActiveScopes::default();
        active.push(ScopeKind::Span, span_wrapper(AttributeMap::new()), false);
        active.frame_entry = Some(Vec::new());
        assert!(tabview_frame_wrapper(&active).is_none());
    }

    #[test]
    fn push_tabview_note_closer_not_at_top_keeps_stack() {
        let mut assembly = WikidotFrameAssembly::new(true, false);
        assembly.stack.push(frame(1, Vec::new()));
        assembly.stack.push(frame(2, Vec::new()));
        assembly.note_opens.insert(1);
        let mut items = vec![TabViewItem::Content(vec![Element::Partial(
            PartialElement::WikidotBlockClose(WikidotBlockCloseKind::Note { head: 1 }),
        )])];
        assembly.push_tabview(&mut items);
        assert_eq!(assembly.stack.len(), 2);
    }

    #[test]
    fn heading_barrier_clears_empty_span_inside_anchor_label() {
        let mut active = ActiveScopes::default();
        let label = Element::Container(Box::new(Container::new(
            ContainerType::HeadingLabel,
            vec![
                Element::Partial(PartialElement::InlineSpanClose(Box::new(cow!("")))),
                Element::Anchor {
                    target: None,
                    attributes: AttributeMap::new(),
                    elements: Box::new(vec![Element::Container(Box::new(
                        Container::new(
                            ContainerType::Span,
                            Vec::new(),
                            AttributeMap::new(),
                        ),
                    ))]),
                },
            ],
            AttributeMap::new(),
        )));
        let mut container = Container::new(
            ContainerType::Header(Heading {
                level: HeadingLevel::One,
                has_toc: false,
            }),
            vec![label],
            AttributeMap::new(),
        );
        let valid = BTreeSet::from([0]);
        let mut ordinal = 0;
        let mut trim_next_break = false;
        lower_wikidot_heading_barrier(
            &mut container,
            &valid,
            &mut ordinal,
            &mut active,
            &mut trim_next_break,
            false,
            &mut None,
        );
        assert!(matches!(
            container.elements(),
            [Element::Anchor { elements, .. }] if elements.is_empty()
        ));
    }

    #[test]
    fn inline_scope_batch26_strip_anchor_if_marker_run_direct() {
        let mut seq = vec![Element::LineBreak];
        strip_anchor_if_marker_run(&mut seq, false);
        assert_eq!(seq.len(), 1);
        strip_anchor_if_marker_run(&mut seq, true);
        assert_eq!(seq.len(), 1);
    }

    #[test]
    fn inline_scope_batch36_has_scored_span_scope_direct() {
        let mut active = ActiveScopes::default();
        assert!(!active.has_scored_span_scope());
        active.push(ScopeKind::Span, span_wrapper(AttributeMap::new()), false);
        assert!(!active.has_scored_span_scope());
        active.push(ScopeKind::Span, span_wrapper(AttributeMap::new()), true);
        assert!(active.has_scored_span_scope());
    }

    #[test]
    fn kill_superseded_scope_handles_outer_absent_from_istack() {
        let mut active = ActiveScopes::default();
        active.push(ScopeKind::Span, span_wrapper(AttributeMap::new()), false);
        active.push(ScopeKind::Span, span_wrapper(AttributeMap::new()), false);
        active.istack.clear();
        active.kill_superseded_scope(0, 1);
        assert_eq!(active.active_positions(), vec![1]);
    }
}
