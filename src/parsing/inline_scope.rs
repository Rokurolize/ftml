use crate::tree::{
    Alignment, AnchorTarget, AttributeMap, Bibliography, BibliographyList,
    BibliographyScopeWrapper, Container, ContainerType, Element, Heading, HeadingReopen,
    InlineFormatKind, LinkLabel, LinkLocation, LinkType, ListItem, Module,
    PartialElement, TabViewItem, TableType, WIKIDOT_BLOCK_CHUNK_PREFIX_MARKER,
    WIKIDOT_CENTER_MONO_LEADING_SPACE_MARKER,
    WIKIDOT_CENTERED_DIV_CLOSE_PARAGRAPH_MARKER, WIKIDOT_CENTERED_RUN_PARAGRAPH_MARKER,
    WIKIDOT_CONTROL_ONLY_PARAGRAPH_MARKER, WIKIDOT_DEFINITION_TERM_NESTED_SPAN_MARKER,
    WIKIDOT_EMPTY_FOOTNOTE_TAIL_BARE_MARKER, WIKIDOT_FORMAT_LABEL_INSIDE_LIST_MARKER,
    WIKIDOT_FORMAT_LABEL_LIST_CLOSE_TAIL_BARE_MARKER,
    WIKIDOT_FORMAT_LABEL_LIST_CLOSE_TAIL_BREAK_MARKER,
    WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER, WIKIDOT_HEADING_REOPEN_MARKER,
    WIKIDOT_HTML_CROSSED_INLINE_MARKER, WIKIDOT_HTML_LINE_BOUNDARY_MARKER,
    WIKIDOT_LIST_ITEM_BLANK_LINE_MARKER, WIKIDOT_LIST_POST_BLANK_GAP_MARKER,
    WIKIDOT_POST_LIST_BLANK_GAP_MARKER, WIKIDOT_QUOTE_BLANK_ANCHOR_MARKER,
    WIKIDOT_QUOTE_EMPTY_EXPLICIT_LIST_MARKER, WIKIDOT_SPAN_LIST_CLOSE_TAIL_BARE_MARKER,
    WIKIDOT_SPAN_LIST_CLOSE_TAIL_BLANK_MARKER, WIKIDOT_SPAN_LIST_CLOSE_TAIL_BREAK_MARKER,
    WIKIDOT_SPAN_LIST_CLOSE_TAIL_FOLD_MARKER, WIKIDOT_SPAN_LIST_CLOSE_TAIL_LEAD_MARKER,
    WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BARE_MARKER,
    WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BLANK_MARKER,
    WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BREAK_MARKER,
    WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_FOLD_MARKER,
    WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_LEAD_MARKER, WIKIDOT_WS_MONO_VANISH_MARKER,
    WikidotBlockCloseKind, WikidotBlockShell, WikidotFrameLink, WikidotTrailingRawShape,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::mem;

const MAX_ACTIVE_INLINE_SCOPES: usize = 101;
pub(super) const WIKIDOT_SCORE_SPAN_UNWRAPPED_ATTRIBUTE: &str =
    "data-ftml-score-span-own-line";
const WIKIDOT_RETAIN_EMPTY_SPAN_MARKER: &str = "data-ftml-retain-empty-span";
const WIKIDOT_PRESERVE_TRAILING_SPACE_MARKER: &str = "data-ftml-preserve-trailing-space";
pub(super) const WIKIDOT_SCORE_ANCHOR_ATTRIBUTE: &str = "data-ftml-score-anchor";
pub(super) const WIKIDOT_SCORE_ANCHOR_AFTER_LIST_ATTRIBUTE: &str =
    "data-ftml-score-anchor-after-list";
pub(super) const WIKIDOT_SCORE_ANCHOR_AFTER_ANCHOR_BREAK_ATTRIBUTE: &str =
    "data-ftml-score-anchor-after-anchor-break";
pub(super) const WIKIDOT_SCORE_ANCHOR_AFTER_ANCHOR_BLANK_ATTRIBUTE: &str =
    "data-ftml-score-anchor-after-anchor-blank";
pub(super) const WIKIDOT_SCORE_ANCHOR_UNWRAPPED_ATTRIBUTE: &str =
    "data-ftml-score-anchor-own-line";
pub(super) const WIKIDOT_LITERAL_NESTED_ANCHOR_ATTRIBUTE: &str =
    "data-ftml-literal-nested-anchor";
pub(super) const WIKIDOT_SCORE_KEEP_PRECEDING_BREAK_ATTRIBUTE: &str =
    "data-ftml-score-keep-prev-break";
pub(super) const WIKIDOT_SCORE_KEEP_CLOSING_BREAK_ATTRIBUTE: &str =
    "data-ftml-score-keep-close-break";
pub(super) const WIKIDOT_SCORE_KEEP_TRAILING_BREAK_ATTRIBUTE: &str =
    "data-ftml-score-keep-trail-break";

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
            ScopeWrapper::Container { ctype, attributes } => {
                Element::Container(Container::new(*ctype, elements, attributes.clone()))
            }
            ScopeWrapper::Color { color, background } => Element::Color {
                color: color.clone(),
                background: *background,
                elements,
                attributes: AttributeMap::new(),
            },
            ScopeWrapper::Anchor { attributes, target } => Element::Anchor {
                target: *target,
                attributes: attributes.clone(),
                elements,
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
            return None;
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

    /// Whether a span or size scope is open (sptail: post-list blank tails
    /// keep their breaks inside those scopes; other scope kinds alone do
    /// not take the blank-tail path).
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
            elements[index] = Element::Container(Container::new(
                ContainerType::Paragraph,
                vec![elem],
                AttributeMap::new(),
            ));
        }
        index += 1;
    }
}

#[cfg(test)]
fn lower_wikidot_inline_size_scopes<'t>(elements: &mut Vec<Element<'t>>) {
    lower_wikidot_inline_size_scopes_with_bibliographies(elements, None, false);
}

fn merge_wikidot_crossed_html_paragraphs<'t>(elements: &mut Vec<Element<'t>>) {
    let mut index = 0;
    while index + 1 < elements.len() {
        let should_merge = match (&elements[index], &elements[index + 1]) {
            (Element::Container(first), Element::Container(second))
                if first.ctype() == ContainerType::Paragraph
                    && second.ctype() == ContainerType::Paragraph =>
            {
                second.elements().iter().any(|element| match element {
                    Element::Html {
                        contents,
                        attributes,
                    } if attributes
                        .get()
                        .contains_key(WIKIDOT_HTML_CROSSED_INLINE_MARKER) =>
                    {
                        paragraph_has_crossed_html_opener(first, contents)
                    }
                    _ => false,
                })
            }
            _ => false,
        };
        if should_merge {
            let second = elements.remove(index + 1);
            let Element::Container(second) = second else {
                unreachable!();
            };
            let Element::Container(first) = &mut elements[index] else {
                unreachable!();
            };
            first.elements_mut().extend(Vec::from(second));
        } else {
            index += 1;
        }
    }
}

fn paragraph_has_crossed_html_opener(first: &Container<'_>, contents: &str) -> bool {
    let mut text = String::new();
    for element in first.elements() {
        match element {
            Element::Text(value) | Element::LiteralText(value) => text.push_str(value),
            Element::Partial(PartialElement::InlineSpanOpen(..))
                if contents.to_ascii_lowercase().contains("[[/span]]") =>
            {
                return true;
            }
            _ => {}
        }
    }
    let text = text.to_ascii_lowercase();
    let contents = contents.to_ascii_lowercase();
    for name in ["span", "collapsible"] {
        let close = format!("[[/{name}]]");
        if !contents.contains(&close) {
            continue;
        }
        let opener = format!("[[{name}");
        let Some(open) = text.rfind(&opener) else {
            continue;
        };
        let after_name = open + opener.len();
        if !matches!(
            text.as_bytes().get(after_name),
            Some(b']' | b' ' | b'\t' | b'\r' | b'\n')
        ) {
            continue;
        }
        let Some(head_end) = text[after_name..]
            .find("]]")
            .map(|offset| after_name + offset + 2)
        else {
            continue;
        };
        if !text[head_end..].contains(&close) {
            return true;
        }
    }
    false
}

fn repair_wikidot_crossed_div_collapsible_whitespace<'t>(
    elements: &mut Vec<Element<'t>>,
) {
    for element in elements.iter_mut() {
        match element {
            Element::Collapsible {
                elements: children,
                attributes,
                ..
            } => {
                repair_wikidot_crossed_div_collapsible_whitespace(children);
                if attributes
                    .remove(crate::tree::WIKIDOT_COLLAPSIBLE_CROSSED_DIV_MARKER)
                    .is_some()
                {
                    children.push(Element::Text(Cow::Borrowed("\n\n")));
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
        if let Some(Element::Container(container)) = elements.get_mut(index) {
            container.elements_mut().pop();
        }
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

fn scan_element_features(element: &Element<'_>, features: &mut u32) {
    if crossed_tail_inner_ctype(element).is_some() {
        *features |= TREE_FEAT_CROSSED_TAIL;
    }
    match element {
        Element::LiteralText(_) => *features |= TREE_FEAT_LITERAL_TEXT,
        Element::Collapsible { elements, .. } => {
            *features |= TREE_FEAT_COLLAPSIBLE;
            scan_slice_features(elements, features);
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
        Element::Anchor { elements, .. }
        | Element::Color { elements, .. }
        | Element::Include { elements, .. } => scan_slice_features(elements, features),
        Element::WikidotBlockFrame { children, .. } => {
            scan_slice_features(children, features);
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
            for item in items {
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

pub(crate) fn lower_wikidot_inline_size_scopes_with_bibliographies<'t>(
    elements: &mut Vec<Element<'t>>,
    mut bibliographies: Option<&mut BibliographyList<'t>>,
    row_suffix: bool,
) -> Vec<bool> {
    merge_wikidot_crossed_html_paragraphs(elements);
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
                        span_elems[span_elems.len() - 2],
                        Element::LineBreak | Element::LineBreaks(_)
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
            after_blockquote: false,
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
                after_blockquote: false,
            },
        );
        eject_segment_trailing_space(elements);
        drop_empty_inline_scopes(elements);
        splice_wikidot_foster(elements);
        rewrite_block_chunk_prefix(elements, BlockChunkCtx::Block);
    }
    bibliography.set_reopened_wrappers(reopened);
}

fn splice_wikidot_foster<'t>(elements: &mut Vec<Element<'t>>) {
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
            Element::Partial(PartialElement::WikidotFoster(tail)) => spliced.extend(tail),
            element => spliced.push(element),
        }
    }
    *elements = spliced;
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
                for item in items {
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
                *element = Element::Container(Container::new(
                    ContainerType::Paragraph,
                    vec![inner],
                    AttributeMap::new(),
                ));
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
            if let Element::List { attributes, .. } = &mut elements[index] {
                strip_span_list_close_tail_markers(attributes);
                strip_understrike_list_close_tail_markers(attributes);
                strip_format_label_list_close_tail_markers(attributes);
            }
            if drop {
                elements.remove(paragraph_at);
            } else {
                index += 1;
            }
            continue;
        }
        if !matches!(tail, SpanListCloseTail::Bare | SpanListCloseTail::Lead) {
            if let Element::List { attributes, .. } = &mut elements[index] {
                strip_span_list_close_tail_markers(attributes);
                strip_understrike_list_close_tail_markers(attributes);
                strip_format_label_list_close_tail_markers(attributes);
            }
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
            if let Element::List { attributes, .. } = &mut elements[index] {
                strip_span_list_close_tail_markers(attributes);
                strip_understrike_list_close_tail_markers(attributes);
                strip_format_label_list_close_tail_markers(attributes);
            }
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
        if let Element::List { attributes, .. } = &mut elements[index] {
            strip_span_list_close_tail_markers(attributes);
            strip_understrike_list_close_tail_markers(attributes);
            strip_format_label_list_close_tail_markers(attributes);
        }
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

fn format_class_index(kind: InlineFormatKind) -> usize {
    match kind {
        InlineFormatKind::Bold => 0,
        InlineFormatKind::Italics => 1,
        InlineFormatKind::Underline => 2,
        InlineFormatKind::Superscript => 3,
        InlineFormatKind::Subscript => 4,
        InlineFormatKind::Strikethrough => 5,
        InlineFormatKind::Monospace => 6,
    }
}

fn format_fosters_into_explicit_list(ctype: ContainerType) -> bool {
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

fn format_kind_of(ctype: ContainerType) -> Option<InlineFormatKind> {
    match ctype {
        ContainerType::Bold => Some(InlineFormatKind::Bold),
        ContainerType::Italics => Some(InlineFormatKind::Italics),
        ContainerType::Underline => Some(InlineFormatKind::Underline),
        ContainerType::Superscript => Some(InlineFormatKind::Superscript),
        ContainerType::Subscript => Some(InlineFormatKind::Subscript),
        ContainerType::Strikethrough => Some(InlineFormatKind::Strikethrough),
        ContainerType::Monospace => Some(InlineFormatKind::Monospace),
        _ => None,
    }
}

fn subtree_contains_foster_block(element: &Element<'_>) -> bool {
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

fn anchor_scope_dead_by_foster(output: &[Element<'_>]) -> bool {
    match (
        output.iter().position(subtree_contains_anchor_open),
        output.iter().position(subtree_contains_foster_block),
    ) {
        (Some(open), Some(foster)) => open < foster,
        _ => false,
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
                *elements = vec![Element::Container(Container::new(
                    ctype,
                    inner,
                    AttributeMap::new(),
                ))];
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
            output.push(Element::Container(Container::new(
                ContainerType::Paragraph,
                vec![Element::Text(Cow::Borrowed(open_text))],
                AttributeMap::new(),
            )));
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
            Element::Color {
                color,
                background,
                elements: children,
                ..
            } => {
                output.push(Element::Partial(PartialElement::InlineColorOpen(
                    color.clone(),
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

fn is_bare_empty_anchor_attributes(attributes: &AttributeMap<'_>) -> bool {
    attributes
        .get()
        .iter()
        .all(|(key, value)| key == "href" && value.is_empty())
}

fn is_bare_empty_anchor_open(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Partial(PartialElement::InlineAnchorOpen(attributes, None))
            if is_bare_empty_anchor_attributes(attributes)
    )
}

fn is_lone_empty_anchor_open(children: &[Element<'_>]) -> bool {
    children.len() == 1 && is_bare_empty_anchor_open(&children[0])
}

fn match_empty_anchor_close_token(items: &[Element<'_>], start: usize) -> Option<usize> {
    if matches!(
        items.get(start),
        Some(Element::Partial(PartialElement::InlineAnchorClose(_)))
    ) {
        return Some(start + 1);
    }
    let mut matched = 0usize;
    let mut idx = start;
    while let Some(Element::Text(text)) = items.get(idx) {
        let target = &b"[[/a]]"[matched..];
        let bytes = text.as_bytes();
        if bytes.len() > target.len()
            || !bytes
                .iter()
                .zip(target.iter())
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
        {
            return None;
        }
        matched += bytes.len();
        idx += 1;
        if matched == 6 {
            return Some(idx);
        }
    }
    None
}

fn collapse_empty_anchor_multiplicity<'t>(elements: &mut Vec<Element<'t>>) {
    for element in elements.iter_mut() {
        let mut visit = |children: &mut Vec<Element<'t>>| {
            collapse_empty_anchor_multiplicity(children);
        };
        visit_children_mut(element, &mut visit);
    }
    if !elements.iter().any(is_bare_empty_anchor_open) {
        return;
    }
    let items = mem::take(elements);
    let mut output = Vec::with_capacity(items.len());
    let mut i = 0usize;
    while i < items.len() {
        if !is_bare_empty_anchor_open(&items[i]) {
            i += 1;
            continue;
        }
        let mut openers = 0usize;
        let mut scan = i;
        while scan < items.len() && is_bare_empty_anchor_open(&items[scan]) {
            openers += 1;
            scan += 1;
            let mut ws = scan;
            while ws < items.len() && matches!(items[ws], Element::LineBreak) {
                ws += 1;
            }
            if ws < items.len() && is_bare_empty_anchor_open(&items[ws]) {
                scan = ws;
            } else {
                scan = ws;
                break;
            }
        }
        if openers >= 2 {
            let mut closes = 0usize;
            let mut close_scan = scan;
            while let Some(next_pos) = match_empty_anchor_close_token(&items, close_scan)
            {
                closes += 1;
                close_scan = next_pos;
                let ws_start = close_scan;
                while close_scan < items.len()
                    && matches!(items[close_scan], Element::LineBreak)
                {
                    close_scan += 1;
                }
                if match_empty_anchor_close_token(&items, close_scan).is_none() {
                    close_scan = ws_start;
                    break;
                }
            }
            if closes > 0 {
                let mut iter = items.into_iter();
                for _ in 0..i {
                    if let Some(item) = iter.next() {
                        output.push(item);
                    }
                }
                for _ in i..close_scan {
                    let _ = iter.next();
                }
                for _ in 0..openers {
                    output.push(Element::Anchor {
                        elements: Vec::new(),
                        attributes: AttributeMap::new(),
                        target: None,
                    });
                }
                let mut rest: Vec<Element<'t>> = iter.collect();
                collapse_empty_anchor_multiplicity(&mut rest);
                output.extend(rest);
                *elements = output;
                return;
            }
        }
        i += 1;
    }
    *elements = items;
}

fn flatten_anchor_crossing_inline_containers<'t>(elements: &mut Vec<Element<'t>>) {
    flatten_anchor_container_items(elements, false);
}

fn flatten_anchor_container_items<'t>(elements: &mut Vec<Element<'t>>, in_anchor: bool) {
    if !in_anchor
        && !elements.iter().any(|element| {
            matches!(
                element,
                Element::Partial(PartialElement::InlineAnchorOpen(..))
            )
        })
    {
        for element in elements.iter_mut() {
            let mut visit = |children: &mut Vec<Element<'t>>| {
                flatten_anchor_container_items(children, false);
            };
            visit_children_mut(element, &mut visit);
        }
        return;
    }
    let mut output = Vec::with_capacity(elements.len());
    let mut anchors = in_anchor;
    for mut element in mem::take(elements) {
        match &element {
            Element::Partial(PartialElement::InlineAnchorOpen(..)) => {
                anchors = true;
                output.push(element);
                continue;
            }
            Element::Partial(PartialElement::InlineAnchorClose(_)) => {
                anchors = false;
                output.push(element);
                continue;
            }
            _ => {}
        }
        let flattens = anchors
            && (subtree_contains_anchor_producer(&element)
                || subtree_contains_anchor_open(&element));
        if flattens
            && let Element::Container(container) = &mut element
            && let Some(kind) = format_kind_of(container.ctype())
        {
            let mut children = mem::take(container.elements_mut());
            flatten_anchor_container_items(&mut children, true);
            output.push(Element::Partial(PartialElement::InlineFormatOpen(kind)));
            output.extend(children);
            output.push(Element::Partial(PartialElement::InlineFormatClose(kind)));
            continue;
        }
        if flattens
            && let Element::Color {
                color,
                background,
                elements: children,
                ..
            } = &mut element
        {
            let mut children = mem::take(children);
            flatten_anchor_container_items(&mut children, true);
            output.push(Element::Partial(PartialElement::InlineColorOpen(
                color.clone(),
                *background,
            )));
            output.extend(children);
            output.push(Element::Partial(PartialElement::InlineColorClose));
            continue;
        }
        let mut visit = |children: &mut Vec<Element<'t>>| {
            flatten_anchor_container_items(children, anchors);
        };
        visit_children_mut(&mut element, &mut visit);
        output.push(element);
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

fn span_list_close_tail_of(attributes: &AttributeMap<'_>) -> Option<SpanListCloseTail> {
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

fn strip_span_list_close_tail_markers(attributes: &mut AttributeMap<'_>) {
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
fn span_blank_tail_of(attributes: &AttributeMap<'_>) -> bool {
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
fn understrike_list_close_tail_of(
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

fn strip_understrike_list_close_tail_markers(attributes: &mut AttributeMap<'_>) {
    attributes.remove(WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BREAK_MARKER);
    attributes.remove(WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BARE_MARKER);
    attributes.remove(WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_LEAD_MARKER);
    attributes.remove(WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_FOLD_MARKER);
    attributes.remove(WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BLANK_MARKER);
}

/// Whether the list carries the blank-gap companion of a stopped fold tail:
/// the gap after the stopped pair's closer held a blank line (sptail).
fn understrike_tail_blank_of(attributes: &AttributeMap<'_>) -> bool {
    attributes
        .get()
        .contains_key(WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BLANK_MARKER)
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

/// The inverse strong-x sibling of the spanin tail: a span/size scope
/// inside a format pair closed beyond the list the pair crosses. `Break`
/// renders the following paragraph bare with a leading break; `Bare`
/// renders it bare with no inserted leading break.
fn format_label_list_close_tail_of(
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

fn strip_format_label_list_close_tail_markers(attributes: &mut AttributeMap<'_>) {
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
fn stopped_pre_segment(element: &Element<'_>) -> bool {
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

fn clear_stop_marker(element: &mut Element<'_>) {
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

fn format_label_inside_segment(element: &Element<'_>) -> bool {
    let Element::Container(container) = element else {
        return false;
    };
    format_kind_of(container.ctype()).is_some()
        && container
            .attributes()
            .get()
            .contains_key(WIKIDOT_FORMAT_LABEL_INSIDE_LIST_MARKER)
}

fn clear_format_label_inside_marker(element: &mut Element<'_>) {
    if let Element::Container(container) = element {
        container
            .attributes_mut()
            .remove(WIKIDOT_FORMAT_LABEL_INSIDE_LIST_MARKER);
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

fn take_post_blank_gap_mark(list: &mut Element<'_>) -> bool {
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

fn foster_sole_explicit_list<'t>(element: &mut Element<'t>) -> Option<Vec<Element<'t>>> {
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

fn wrap_explicit_list_items(list: &mut Element<'_>, ctype: ContainerType) {
    let Element::List { items, .. } = list else {
        return;
    };
    for item in items.iter_mut() {
        match item {
            ListItem::Elements { elements, .. } => {
                let inner = mem::take(elements);
                elements.push(Element::Container(Container::new(
                    ctype,
                    inner,
                    AttributeMap::new(),
                )));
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

/// Whether the subtree holds a blockquote or heading container at any depth:
/// constructs whose source line an early block rule consumes, so live's
/// stage-1 inline pairing stops at them. A format pair that crosses an
/// explicit list whose item carries one is rejected wholesale.
pub(crate) fn subtree_contains_early_pairing_block(element: &Element<'_>) -> bool {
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
        Element::WikidotBlockFrame { .. } => Some(PreListFlowBlock::Other),
        Element::Collapsible { .. } => Some(PreListFlowBlock::Other),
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
        Element::Color { elements, .. }
        | Element::Anchor { elements, .. }
        | Element::Collapsible { elements, .. } => {
            elements.iter().any(element_has_visible_content)
        }
        Element::WikidotBlockFrame { children, .. } => {
            children.iter().any(element_has_visible_content)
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

pub(crate) fn format_open_marker(text: &str) -> bool {
    matches!(text, "**" | "//" | "__" | "^^" | ",," | "--" | "{{" | "—")
        || (text.len() >= 4 && text.starts_with("##") && text.ends_with('|'))
}

fn pending_starts_with_format_marker(pending: &[Element<'_>]) -> bool {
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
fn pending_ends_with_bare_marker(pending: &[Element<'_>]) -> bool {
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

fn is_close_only_anchor_close_paragraph(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Container(container)
            if container.ctype() == ContainerType::Paragraph
                && matches!(
                    container.elements(),
                    [Element::Partial(PartialElement::InlineAnchorClose(_))]
                )
    )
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

fn format_segment_has_content(elements: &[Element<'_>]) -> bool {
    elements.iter().any(|element| match element {
        Element::LineBreak | Element::LineBreaks(_) => false,
        Element::Text(text) => !text.trim().is_empty(),
        _ => true,
    })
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
    for item in items {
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

/// Flush the collected run for a segmented format crossing an explicit list
/// or a `[[code]]` block. Leading breaks are trimmed except for the
/// own-line opener of the pair (live renders that leading chunk as a
/// paragraph chunk, CK61) and for a run seeded by a code boundary (live keeps
/// the break between the code div and the following content). An empty or
/// break-only run is dropped unless the pair is stopped at the boundary (its
/// content continues unstyled), or it is the own-line opener (kept and
/// tagged `WIKIDOT_BLOCK_CHUNK_PREFIX_MARKER`), or it was seeded by a code
/// boundary (emitted as a format segment); otherwise it becomes a format
/// segment (formed), tagged for the stopped-pair family and the own-line
/// opener family when applicable.
struct FormatSegmentFlags {
    ctype: ContainerType,
    stop_at_list: bool,
    boundary_seen: bool,
    keep_leading_breaks: bool,
    wrap_lead: bool,
    keep_one_leading_break: bool,
}

fn seal_format_segment<'t>(
    output: &mut Vec<Element<'t>>,
    run: &mut Vec<Element<'t>>,
    formed: &mut bool,
    flags: FormatSegmentFlags,
) {
    let FormatSegmentFlags {
        ctype,
        stop_at_list,
        boundary_seen,
        keep_leading_breaks,
        wrap_lead,
        keep_one_leading_break,
    } = flags;
    let first_list = !boundary_seen;
    // Only runs after a boundary lose their leading breaks. The first
    // (pre-list) segment is styled — crossing or stopped — and live keeps the
    // opener-line break(s) inside its format span
    // (`__\na` renders `<span style="text-decoration: underline;"><br>a<br></span>`).
    if !first_list && !keep_leading_breaks {
        if keep_one_leading_break {
            keep_single_leading_break(run);
        } else {
            while matches!(
                run.first(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            ) {
                run.remove(0);
            }
        }
    }
    if stop_at_list && boundary_seen {
        output.extend(mem::take(run));
        return;
    }
    if format_segment_has_content(run) || (keep_leading_breaks && !run.is_empty()) {
        *formed = true;
        let mut attributes = AttributeMap::new();
        if stop_at_list {
            attributes.insert(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER, Cow::Borrowed(""));
        }
        if first_list && !stop_at_list && wrap_lead {
            // The own-line opener of the pair: live renders the leading chunk as a paragraph chunk.
            attributes.insert(WIKIDOT_BLOCK_CHUNK_PREFIX_MARKER, Cow::Borrowed(""));
        }
        output.push(Element::Container(Container::new(
            ctype,
            mem::take(run),
            attributes,
        )));
        return;
    }
    if first_list
        && !run.is_empty()
        && run
            .iter()
            .all(|e| matches!(e, Element::LineBreak | Element::LineBreaks(_)))
    {
        // A break-only leading chunk (own-line opener of the pair, or the
        // break-only pre segment of a stopped pair). Live emits it as a
        // segment; paragraph-wrap it only when `wrap_lead` (text-first / CK61
        // shapes). Code-first items keep the chunk bare (no <p>) but the
        // segment itself must remain (item 85 / 84a own-line,
        // harvest-markwrap). A stopped pair tags it so lowering leaves the
        // enclosing scope's stack entry in place (`stopped_pre_segment`).
        *formed = true;
        let mut attributes = AttributeMap::new();
        if stop_at_list {
            attributes.insert(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER, Cow::Borrowed(""));
        } else if wrap_lead {
            attributes.insert(WIKIDOT_BLOCK_CHUNK_PREFIX_MARKER, Cow::Borrowed(""));
        }
        output.push(Element::Container(Container::new(
            ctype,
            mem::take(run),
            attributes,
        )));
        return;
    }
    run.clear();
}

fn segment_format_run<'t>(
    elements: Vec<Element<'t>>,
    ctype: ContainerType,
    formed: &mut bool,
    stop_at_list: bool,
) -> Vec<Element<'t>> {
    let label_inside = label_scope_straddles_list(&elements);
    let mut output = Vec::with_capacity(elements.len());
    let mut run: Vec<Element<'t>> = Vec::new();
    let mut seen_list = false;
    // A run seeded by a code block keeps its leading break(s); live keeps
    // the break between the code div and the following content.
    let mut run_starts_after_code = false;
    let mut run_follows_blank_gap = false;
    let mut prev_list_post_blank = false;
    for element in elements {
        if matches!(
            element,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        ) {
            let keep_all = mem::replace(&mut run_starts_after_code, false);
            if prev_list_post_blank && !keep_all {
                let leading = run
                    .iter()
                    .take_while(|element| {
                        matches!(element, Element::LineBreak | Element::LineBreaks(_))
                    })
                    .count();
                if leading > 1 {
                    run.drain(..leading - 1);
                }
            }
            seal_format_segment(
                &mut output,
                &mut run,
                formed,
                FormatSegmentFlags {
                    ctype,
                    stop_at_list,
                    boundary_seen: seen_list,
                    keep_leading_breaks: keep_all || prev_list_post_blank,
                    wrap_lead: !seen_list
                        && !stop_at_list
                        && formed_chunk_wraps(&element)
                        && !format_close_inside_list(&element, ctype),
                    keep_one_leading_break: mem::replace(
                        &mut run_follows_blank_gap,
                        false,
                    ),
                },
            );
            let mut list = element;
            if let Element::List { attributes, .. } = &mut list
                && attributes
                    .remove(WIKIDOT_POST_LIST_BLANK_GAP_MARKER)
                    .is_some()
            {
                run_follows_blank_gap = true;
            }
            prev_list_post_blank = take_post_blank_gap_mark(&mut list);
            segment_format_list_items(
                &mut list,
                ctype,
                formed,
                stop_at_list,
                label_inside,
            );
            output.push(list);
            seen_list = true;
        } else if let Element::Code(mut code) = element {
            // Live segments the format pair around a [[code]] block inside
            // the item: the code div stays bare, and the pair re-forms on
            // the far side (wrapping the code block's inline content in
            // `<pre>` too).
            seal_format_segment(
                &mut output,
                &mut run,
                formed,
                FormatSegmentFlags {
                    ctype,
                    stop_at_list,
                    boundary_seen: seen_list,
                    keep_leading_breaks: mem::replace(&mut run_starts_after_code, false),
                    wrap_lead: true,
                    keep_one_leading_break: mem::replace(
                        &mut run_follows_blank_gap,
                        false,
                    ),
                },
            );
            if let Some(kind) = format_kind_of(ctype) {
                code.wikidot_code_format_wrappers.push(kind);
            }
            output.push(Element::Code(code));
            seen_list = true;
            run_starts_after_code = true;
        } else {
            run.push(element);
        }
    }
    let post_blank_gap = prev_list_post_blank && !run_starts_after_code;
    if post_blank_gap {
        let leading = run
            .iter()
            .take_while(|element| {
                matches!(element, Element::LineBreak | Element::LineBreaks(_))
            })
            .count();
        if leading > 1 {
            run.drain(..leading - 1);
        }
    } else if !run_starts_after_code {
        if run_follows_blank_gap {
            keep_single_leading_break(&mut run);
        } else {
            while matches!(
                run.first(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            ) {
                run.remove(0);
            }
        }
    }
    if stop_at_list && seen_list {
        output.extend(run);
    } else if format_segment_has_content(&run)
        || (run_starts_after_code && !run.is_empty())
        || (post_blank_gap && !run.is_empty())
    {
        *formed = true;
        output.push(Element::Container(Container::new(
            ctype,
            run,
            AttributeMap::new(),
        )));
    }
    output
}

fn segment_format_list_items<'t>(
    list: &mut Element<'t>,
    ctype: ContainerType,
    formed: &mut bool,
    stop_at_list: bool,
    label_inside: bool,
) {
    let Element::List { items, .. } = list else {
        return;
    };
    for item in items.iter_mut() {
        match item {
            ListItem::Elements { elements, .. } => {
                if !stop_at_list {
                    let inner = mem::take(elements);
                    *elements = segment_format_run(inner, ctype, formed, stop_at_list);
                    if label_inside {
                        for element in elements.iter_mut() {
                            if let Element::Container(container) = element
                                && container.ctype() == ctype
                            {
                                container.attributes_mut().insert(
                                    WIKIDOT_FORMAT_LABEL_INSIDE_LIST_MARKER,
                                    Cow::Borrowed(""),
                                );
                            }
                        }
                    }
                }
            }
            ListItem::SubList { element } => {
                if !stop_at_list {
                    segment_format_list_items(
                        element,
                        ctype,
                        formed,
                        stop_at_list,
                        label_inside,
                    );
                }
            }
        }
    }
}

/// Re-open a bare color scope inside the items of an explicit list it
/// crosses. Live styles each item's content with the continuing color
/// (exactly like the container formats' `segment_format_list_items`); the
/// hand-rolled Color segmentation below only split the runs around the list.
/// A pair that closes inside an item is left alone: that shape is already
/// resolved by the inline-scope lowering (its close partial lives in the
/// item), and re-wrapping here would double the scope.
fn segment_color_list_items<'t>(
    list: &mut Element<'t>,
    color: Cow<'t, str>,
    background: bool,
) {
    let Element::List { items, .. } = list else {
        return;
    };
    for item in items.iter_mut() {
        match item {
            ListItem::Elements { elements, .. } => {
                let inner = mem::take(elements);
                *elements = segment_color_run(inner, &color, background);
            }
            ListItem::SubList { element } => {
                segment_color_list_items(element, color.clone(), background);
            }
        }
    }
}

fn segment_color_run<'t>(
    elements: Vec<Element<'t>>,
    color: &Cow<'t, str>,
    background: bool,
) -> Vec<Element<'t>> {
    let mut output = Vec::with_capacity(elements.len());
    let mut run: Vec<Element<'t>> = Vec::new();
    let mut seen_list = false;
    for element in elements {
        if matches!(
            element,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        ) {
            if seen_list {
                strip_leading_breaks(&mut run);
            }
            if format_segment_has_content(&run) {
                output.push(Element::Color {
                    color: color.clone(),
                    background,
                    elements: mem::take(&mut run),
                    attributes: AttributeMap::new(),
                });
            } else {
                run.clear();
            }
            let mut list = element;
            segment_color_list_items(&mut list, color.clone(), background);
            output.push(list);
            seen_list = true;
        } else {
            run.push(element);
        }
    }
    if seen_list {
        strip_leading_breaks(&mut run);
    }
    if format_segment_has_content(&run) {
        output.push(Element::Color {
            color: color.clone(),
            background,
            elements: run,
            attributes: AttributeMap::new(),
        });
    }
    output
}

/// Whether the pair a format container of `ctype` opens closes inside `list`
/// (an item subtree holds the pair's close partial). Live keeps the pre-list
/// chunk of such a pair bare; only a pair closing beyond the list earns the
/// paragraph wrapper.
fn format_close_inside_list(list: &Element<'_>, ctype: ContainerType) -> bool {
    let Some(kind) = format_kind_of(ctype) else {
        return false;
    };
    let mut found = false;
    let mut visitor = |children: &[Element<'_>]| {
        for element in children {
            if let Element::Partial(PartialElement::InlineFormatClose(k)) = element
                && *k == kind
            {
                found = true;
            }
        }
    };
    visit_children(list, &mut visitor);
    found
}

fn color_close_inside_list(list: &Element<'_>) -> bool {
    let Element::List { items, .. } = list else {
        return false;
    };
    items.iter().any(|item| match item {
        ListItem::Elements { elements, .. } => {
            elements.iter().any(|element| match element {
                Element::Partial(PartialElement::InlineColorClose) => true,
                Element::List { .. } => color_close_inside_list(element),
                _ => false,
            })
        }
        ListItem::SubList { element } => color_close_inside_list(element),
    })
}

pub(crate) fn literalises_around_explicit_list(element: &Element<'_>) -> bool {
    let Element::Container(container) = element else {
        return false;
    };
    if format_kind_of(container.ctype()).is_none() {
        return false;
    }
    if !container.elements().iter().any(|child| {
        matches!(
            child,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        )
    }) {
        return false;
    }
    if container.elements().iter().any(is_wikidot_flow_block) {
        return false;
    }
    subtree_contains_native_list(element)
        || container.elements().iter().any(|child| {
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

fn split_trailing_breaks_after_anchor_close<'t>(
    elements: &mut Vec<Element<'t>>,
) -> Vec<Element<'t>> {
    if !elements.iter().any(|element| {
        matches!(
            element,
            Element::Partial(PartialElement::InlineAnchorClose(_))
        )
    }) {
        return Vec::new();
    }
    let mut split = 0usize;
    for element in elements.iter().rev() {
        if matches!(element, Element::LineBreak | Element::LineBreaks(_)) {
            split += 1;
        } else {
            break;
        }
    }
    if split == 0 {
        Vec::new()
    } else {
        elements.split_off(elements.len() - split)
    }
}

fn literalised_color<'t>(
    color: &Cow<'t, str>,
    background: bool,
    children: Vec<Element<'t>>,
) -> Vec<Element<'t>> {
    let open = if background {
        format!("###{}|", color)
    } else {
        format!("##{}|", color)
    };
    let mut output = Vec::with_capacity(children.len() + 2);
    output.push(Element::Text(Cow::Owned(open)));
    output.extend(trim_post_list_leading_breaks(children));
    output.push(Element::Text(Cow::Borrowed("##")));
    output
}

/// Whether a format container's explicit-list crossing runs through an
/// anchor's scope controls: an anchor open stranded on one side of the
/// list with its close on the other. Segmenting such a container freezes
/// it as an element outside the scope nesting live rebuilds at the
/// boundary (the items reopen scopes in chain order while the pre/post
/// segments nest the container outside them). Balanced anchor pairs
/// wholly inside one run segment normally. A span/size/color scope
/// opening inside the runs means the format is (at least partly) outer
/// in source order, which segmentation already nests correctly, so those
/// shapes keep the segmented path.
fn anchor_straddles_explicit_list(children: &[Element<'_>]) -> bool {
    fn is_scope_open(element: &Element<'_>) -> bool {
        match element {
            Element::Partial(
                PartialElement::InlineSpanOpen(..)
                | PartialElement::InlineSizeOpen(..)
                | PartialElement::InlineColorOpen(..),
            ) => true,
            Element::Container(container) => {
                matches!(container.ctype(), ContainerType::Span | ContainerType::Size)
            }
            Element::Color { .. } => true,
            _ => false,
        }
    }
    fn count_controls(
        element: &Element<'_>,
        opens: &mut usize,
        closes: &mut usize,
        scope_opens: &mut usize,
    ) {
        if is_scope_open(element) {
            *scope_opens += 1;
        }
        match element {
            Element::Partial(PartialElement::InlineAnchorOpen(..)) => *opens += 1,
            Element::Partial(PartialElement::InlineAnchorClose(_)) => *closes += 1,
            Element::Anchor { elements, .. } => {
                for child in elements {
                    count_controls(child, opens, closes, scope_opens);
                }
            }
            _ => {
                if let Some(nested) = subtree_children(element) {
                    for child in nested {
                        count_controls(child, opens, closes, scope_opens);
                    }
                }
            }
        }
    }
    let mut open_before = 0;
    let mut close_before = 0;
    let mut open_after = 0;
    let mut close_after = 0;
    let mut scope_opens_in_runs = 0;
    let mut seen_list = false;
    for child in children {
        if matches!(
            child,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        ) {
            seen_list = true;
            continue;
        }
        let (mut opens, mut closes, mut scope_opens) = (0, 0, 0);
        count_controls(child, &mut opens, &mut closes, &mut scope_opens);
        scope_opens_in_runs += scope_opens;
        if seen_list {
            open_after += opens;
            close_after += closes;
        } else {
            open_before += opens;
            close_before += closes;
        }
    }
    scope_opens_in_runs == 0
        && ((open_before > 0 && close_after > 0) || (close_before > 0 && open_after > 0))
}

fn format_explicit_list_segments<'t>(
    element: &mut Element<'t>,
) -> Option<Vec<Element<'t>>> {
    if matches!(element, Element::Color { .. }) {
        let crosses_list = match element {
            Element::Color { elements, .. } => elements.iter().any(|child| {
                matches!(
                    child,
                    Element::List {
                        wikidot_explicit_block: true,
                        ..
                    }
                )
            }),
            _ => false,
        };
        let has_flow = match element {
            Element::Color { elements, .. } => elements.iter().any(is_wikidot_flow_block),
            _ => false,
        };
        if !crosses_list || has_flow {
            if let Element::Color { attributes, .. } = element {
                strip_span_list_close_tail_markers(attributes);
                strip_understrike_list_close_tail_markers(attributes);
                strip_format_label_list_close_tail_markers(attributes);
            }
            return None;
        }
        // A color pair that crosses an explicit list whose item subtree holds
        // a blank-line paragraph break, a native list, or an early-pairing
        // block (blockquote/heading) or flow block is rejected by live like
        // the container formats: the markers stay literal. The stopped color
        // inside a span/size/anchor body keeps its own segmentation below.
        let crosses_poison_list = match element {
            Element::Color { elements, .. } => elements.iter().any(|child| {
                matches!(
                    child,
                    Element::List {
                        wikidot_explicit_block: true,
                        ..
                    }
                ) && (subtree_contains_blank_line_item(child)
                    || subtree_contains_early_pairing_block(child)
                    || subtree_contains_flow_block(child))
            }),
            _ => false,
        };
        let (
            color_clone,
            bg_clone,
            understrike_tail_mark,
            understrike_blank,
            stops_at_list,
        ) = match element {
            Element::Color {
                color,
                background,
                attributes,
                ..
            } => (
                color.clone(),
                *background,
                understrike_list_close_tail_of(attributes),
                understrike_tail_blank_of(attributes),
                attributes
                    .get()
                    .contains_key(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER),
            ),
            _ => return None,
        };
        if (subtree_contains_native_list(element) || crosses_poison_list)
            && !stops_at_list
        {
            let Element::Color {
                elements,
                attributes,
                ..
            } = element
            else {
                unreachable!("color element checked above")
            };
            strip_span_list_close_tail_markers(attributes);
            strip_understrike_list_close_tail_markers(attributes);
            strip_format_label_list_close_tail_markers(attributes);
            let children = std::mem::take(elements);
            return Some(literalised_color(&color_clone, bg_clone, children));
        }
        if !stops_at_list {
            let Element::Color {
                elements,
                attributes,
                ..
            } = element
            else {
                unreachable!("color element checked above")
            };
            strip_span_list_close_tail_markers(attributes);
            strip_understrike_list_close_tail_markers(attributes);
            strip_format_label_list_close_tail_markers(attributes);
            let mut replacement = Vec::with_capacity(elements.len() + 2);
            replacement.push(Element::Partial(PartialElement::InlineColorOpen(
                color_clone,
                bg_clone,
            )));
            replacement.extend(std::mem::take(elements));
            replacement.push(Element::Partial(PartialElement::InlineColorClose));
            let mut cleaned = Vec::with_capacity(replacement.len());
            for element in replacement {
                if matches!(element, Element::LineBreak | Element::LineBreaks(_))
                    && matches!(
                        cleaned.last(),
                        Some(Element::List {
                            wikidot_explicit_block: true,
                            ..
                        })
                    )
                {
                    continue;
                }
                cleaned.push(element);
            }
            return Some(cleaned);
        }
        if let Element::Color { elements, .. } = element {
            let children = std::mem::take(elements);
            let mut segmented: Vec<Element<'t>> = Vec::new();
            let mut current_run: Vec<Element<'t>> = Vec::new();
            let mut seen_list = false;
            for child in children {
                match &child {
                    Element::List {
                        wikidot_explicit_block: true,
                        ..
                    } => {
                        // Mirror `seal_format_segment`: post-boundary runs
                        // lose leading breaks, so the newline after the list
                        // does not become a leading `<br>` in the post-list
                        // segment (anchres R1: the color tail was
                        // keep-everything, unlike the Container path). The
                        // first (pre-list) run keeps them for a stopped pair
                        // like it already does for a crossing one: live keeps
                        // the opener-line break inside the color span
                        // (`##red|\na` renders `<span color><br>a<br></span>`).
                        if seen_list {
                            strip_leading_breaks(&mut current_run);
                        }
                        if !current_run.is_empty() {
                            let mut seg_attrs = AttributeMap::new();
                            if stops_at_list && !seen_list {
                                seg_attrs.insert(
                                    WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER,
                                    Cow::Borrowed(""),
                                );
                            }
                            if stops_at_list && seen_list {
                                segmented.append(&mut current_run);
                            } else {
                                let mut segment_children =
                                    std::mem::take(&mut current_run);
                                let trailing = if stops_at_list {
                                    split_trailing_breaks_after_anchor_close(
                                        &mut segment_children,
                                    )
                                } else {
                                    Vec::new()
                                };
                                segmented.push(Element::Color {
                                    color: color_clone.clone(),
                                    background: bg_clone,
                                    elements: segment_children,
                                    attributes: seg_attrs,
                                });
                                segmented.extend(trailing);
                                current_run.clear();
                            }
                            if !(stops_at_list && seen_list) {
                                current_run.clear();
                            }
                        }
                        let mut list = child;
                        if !stops_at_list && !color_close_inside_list(&list) {
                            segment_color_list_items(
                                &mut list,
                                color_clone.clone(),
                                bg_clone,
                            );
                        }
                        segmented.push(list);
                        seen_list = true;
                    }
                    _ => {
                        current_run.push(child);
                    }
                }
            }
            if seen_list {
                strip_leading_breaks(&mut current_run);
            }
            if !current_run.is_empty() {
                if stops_at_list && seen_list {
                    segmented.append(&mut current_run);
                } else {
                    segmented.push(Element::Color {
                        color: color_clone.clone(),
                        background: bg_clone,
                        elements: current_run,
                        attributes: AttributeMap::new(),
                    });
                }
            }
            if let Some(tail_mark) = understrike_tail_mark
                && stops_at_list
            {
                let marker = match tail_mark {
                    SpanListCloseTail::Break => {
                        WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BREAK_MARKER
                    }
                    SpanListCloseTail::Bare => {
                        WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BARE_MARKER
                    }
                    SpanListCloseTail::Lead => {
                        WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_LEAD_MARKER
                    }
                    SpanListCloseTail::Fold => {
                        WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_FOLD_MARKER
                    }
                    SpanListCloseTail::Blank => {
                        unreachable!("blank tails only stamp the span family")
                    }
                };
                for elem in segmented.iter_mut() {
                    if let Element::List { attributes, .. } = elem {
                        attributes.insert(marker, Cow::Borrowed(""));
                    }
                }
            }
            if understrike_blank && stops_at_list {
                for elem in segmented.iter_mut() {
                    if let Element::List { attributes, .. } = elem {
                        attributes.insert(
                            WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BLANK_MARKER,
                            Cow::Borrowed(""),
                        );
                    }
                }
            }
            return Some(segmented);
        }
        return None;
    }

    let Element::Container(container) = &element else {
        return None;
    };
    let kind = format_kind_of(container.ctype())?;
    let ctype = container.ctype();
    let crosses_list = container.elements().iter().any(|child| {
        matches!(
            child,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        )
    });
    if !crosses_list || container.elements().iter().any(is_wikidot_flow_block) {
        let Element::Container(container) = element else {
            unreachable!()
        };
        strip_span_list_close_tail_markers(container.attributes_mut());
        strip_understrike_list_close_tail_markers(container.attributes_mut());
        strip_format_label_list_close_tail_markers(container.attributes_mut());
        return None;
    }
    // A format pair that crosses an explicit list whose subtree holds a
    // flow block (an unquoted `[[div]]`/`[[note]]`/`[[=]]`/collapsible/
    // math block inside an item, at any nesting depth) is rejected by live:
    // the markers stay literal and the list parses normally. Quoted flow
    // lines inside the item either already literalise via the native-list
    // poison below or vanish from the item before lowering.
    let crosses_flow_list = container.elements().iter().any(|child| {
        matches!(
            child,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        ) && subtree_contains_flow_block(child)
    });
    // A blank line inside a crossed item is a real paragraph break to live's
    // stage-1 inline pairing, and a blockquote/heading source line is consumed
    // by an early rule there; either stops the pair, literalising both markers.
    let crosses_blank_list = container.elements().iter().any(|child| {
        matches!(
            child,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        ) && subtree_contains_blank_line_item(child)
    });
    let crosses_early_list = container.elements().iter().any(|child| {
        matches!(
            child,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        ) && subtree_contains_early_pairing_block(child)
    });
    let poisoned = subtree_contains_native_list(element)
        || crosses_flow_list
        || crosses_blank_list
        || crosses_early_list;
    let Element::Container(container) = element else {
        unreachable!()
    };
    let tail_mark = span_list_close_tail_of(container.attributes());
    let understrike_tail_mark = understrike_list_close_tail_of(container.attributes());
    let label_tail_mark = format_label_list_close_tail_of(container.attributes());
    let span_blank = span_blank_tail_of(container.attributes());
    let understrike_blank = understrike_tail_blank_of(container.attributes());
    let stops_at_list = container
        .attributes()
        .get()
        .contains_key(WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER);
    let children = mem::take(container.elements_mut());
    let literalised = |children: Vec<Element<'t>>| {
        // Strikethrough's `--` renders as an em dash in live Wikidot text;
        // emit the typographed form so the literal markers match.
        let (open_marker, close_marker) = match kind {
            InlineFormatKind::Strikethrough => ("—", "—"),
            _ => (kind.open_marker(), kind.close_marker()),
        };
        let mut output = Vec::with_capacity(children.len() + 2);
        output.push(Element::Text(Cow::Borrowed(open_marker)));
        output.extend(children);
        output.push(Element::Text(Cow::Borrowed(close_marker)));
        output
    };
    if poisoned {
        // The post-list run attaches to the list on live (never
        // `</ul><br>c**`): drop the source newline that follows each
        // crossed list before re-emitting the body under literal markers.
        // The pair's classified tail shape rides the crossed lists to the
        // post-list run: root lowering unwraps the run's paragraph when the
        // literalised close marker sits between it and the list
        // (m3x3 `</ul>**y`, not `</ul>**<p>y</p>`).
        let mut orphaned = trim_post_list_leading_breaks(children);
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
        return Some(literalised(orphaned));
    }
    if !stops_at_list
        && anchor_straddles_explicit_list(&children)
        && !subtree_contains_flow_block(element)
    {
        // A format pair whose list crossing runs through an anchor's scope
        // controls (open stranded on one side, close on the other):
        // segmenting it would freeze the container as an element outside
        // the scope nesting live rebuilds at the boundary, while the items
        // reopen scopes in chain order (spadj cell 3: pre/tail
        // `<strong><span>` vs live `<span><strong>`, item already right).
        // Flatten to scope partials so boundary sync governs the order in
        // every segment; the anchor still dies at the list in lowering.
        // The pair's post-list tail shape rides to the list exactly like
        // the segmented path below. (A stopped pair keeps its unstyled
        // segmented handling; poisoned shapes literalise above.)
        let mut flattened = Vec::with_capacity(children.len() + 2);
        flattened.push(Element::Partial(PartialElement::InlineFormatOpen(kind)));
        let tail_marker = tail_mark.map(|tail_mark| match tail_mark {
            SpanListCloseTail::Break => WIKIDOT_SPAN_LIST_CLOSE_TAIL_BREAK_MARKER,
            SpanListCloseTail::Bare => WIKIDOT_SPAN_LIST_CLOSE_TAIL_BARE_MARKER,
            SpanListCloseTail::Lead => WIKIDOT_SPAN_LIST_CLOSE_TAIL_LEAD_MARKER,
            SpanListCloseTail::Blank => WIKIDOT_SPAN_LIST_CLOSE_TAIL_BLANK_MARKER,
            SpanListCloseTail::Fold => WIKIDOT_SPAN_LIST_CLOSE_TAIL_FOLD_MARKER,
        });
        let mut run_start = false;
        for mut child in children {
            if let Element::List { attributes, .. } = &mut child {
                if let Some(marker) = tail_marker {
                    attributes.insert(marker, Cow::Borrowed(""));
                }
                run_start = true;
            } else if run_start
                && matches!(child, Element::LineBreak | Element::LineBreaks(_))
            {
                continue;
            } else {
                run_start = false;
            }
            flattened.push(child);
        }
        flattened.push(Element::Partial(PartialElement::InlineFormatClose(kind)));
        return Some(flattened);
    }
    let mut formed = false;
    let mut segmented = segment_format_run(children, ctype, &mut formed, stops_at_list);
    let formed = formed || stops_at_list;
    if let Some(tail_mark) = tail_mark
        && formed
    {
        // The closed format pair beyond this explicit list (spanin family)
        // hands its post-list tail shape to the list, so root lowering can
        // apply it to the span-content paragraph that follows the list. The
        // fold shape (pair closer immediately followed by the enclosing
        // scope close, pw90's frozen item-21 remainder) rides the same
        // channel: root lowering suppresses the synthetic post-list
        // continuation break for it.
        let marker = match tail_mark {
            SpanListCloseTail::Break => WIKIDOT_SPAN_LIST_CLOSE_TAIL_BREAK_MARKER,
            SpanListCloseTail::Bare => WIKIDOT_SPAN_LIST_CLOSE_TAIL_BARE_MARKER,
            SpanListCloseTail::Lead => WIKIDOT_SPAN_LIST_CLOSE_TAIL_LEAD_MARKER,
            SpanListCloseTail::Blank => WIKIDOT_SPAN_LIST_CLOSE_TAIL_BLANK_MARKER,
            SpanListCloseTail::Fold => WIKIDOT_SPAN_LIST_CLOSE_TAIL_FOLD_MARKER,
        };
        for element in segmented.iter_mut() {
            if let Element::List { attributes, .. } = element {
                attributes.insert(marker, Cow::Borrowed(""));
            }
        }
    }
    if let Some(tail_mark) = understrike_tail_mark
        && stops_at_list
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
        for element in segmented.iter_mut() {
            if let Element::List { attributes, .. } = element {
                attributes.insert(marker, Cow::Borrowed(""));
            }
        }
    }
    // Sptail blank tails ride the same hand-off: the spanin blank mark only
    // for formed pairs (like the spanin tail above), the stopped companion
    // for stopped pairs (like the understrike tail above).
    if span_blank && formed {
        for element in segmented.iter_mut() {
            if let Element::List { attributes, .. } = element {
                attributes
                    .insert(WIKIDOT_SPAN_LIST_CLOSE_TAIL_BLANK_MARKER, Cow::Borrowed(""));
            }
        }
    }
    if understrike_blank && stops_at_list {
        for element in segmented.iter_mut() {
            if let Element::List { attributes, .. } = element {
                attributes.insert(
                    WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BLANK_MARKER,
                    Cow::Borrowed(""),
                );
            }
        }
    }
    if let Some(tail_mark) = label_tail_mark
        && formed
    {
        // Inverse strong-x shape: the pair's tail segment closed a span/size
        // scope beyond the list, so the paragraph after the list carries
        // this tail shape instead of a paragraph wrapper.
        let marker = match tail_mark {
            SpanListCloseTail::Break => WIKIDOT_FORMAT_LABEL_LIST_CLOSE_TAIL_BREAK_MARKER,
            SpanListCloseTail::Bare => WIKIDOT_FORMAT_LABEL_LIST_CLOSE_TAIL_BARE_MARKER,
            SpanListCloseTail::Lead => WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_LEAD_MARKER,
            SpanListCloseTail::Fold => WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_FOLD_MARKER,
            SpanListCloseTail::Blank => {
                unreachable!("blank tails only stamp the span family")
            }
        };
        for element in segmented.iter_mut() {
            if let Element::List { attributes, .. } = element {
                attributes.insert(marker, Cow::Borrowed(""));
            }
        }
    }
    if formed {
        Some(segmented)
    } else {
        Some(literalised(segmented))
    }
}

fn format_kind_literalised_around_flow_block(
    element: &Element<'_>,
) -> Option<InlineFormatKind> {
    let Element::Container(container) = element else {
        return None;
    };
    let kind = format_kind_of(container.ctype())?;
    container
        .elements()
        .iter()
        .any(is_wikidot_flow_block)
        .then_some(kind)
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

/// Split every format container in this sequence that holds an inline-kind
/// `[[code]]` block into segments around it: the code div stays bare, and
/// the pair re-forms on the far side, reopening its format wrapper inside
/// the code block's `<pre>` content (rendered from the code element's
/// wrapper list). Live keeps the break between the code div and the
/// following content in the re-formed segment.
fn split_code_children_of_format_containers<'t>(elements: &mut Vec<Element<'t>>) {
    if !elements.iter().any(|element| {
        matches!(
            element,
            Element::Container(container)
                if format_kind_of(container.ctype()).is_some()
                    && container
                        .elements()
                        .iter()
                        .any(|child| matches!(child, Element::Code(_)))
        )
    }) {
        return;
    }
    let original = mem::take(elements);
    let mut output = Vec::with_capacity(original.len());
    for mut element in original {
        let split = matches!(
            &element,
            Element::Container(container)
                if format_kind_of(container.ctype()).is_some()
                    && container
                        .elements()
                        .iter()
                        .any(|child| matches!(child, Element::Code(_)))
        );
        if !split {
            output.push(element);
            continue;
        }
        let Element::Container(container) = &mut element else {
            unreachable!()
        };
        let ctype = container.ctype();
        let children = mem::take(container.elements_mut());
        let mut formed = false;
        output.extend(segment_format_run(children, ctype, &mut formed, false));
    }
    *elements = output;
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
                            replacement.push(Element::Container(Container::new(
                                ContainerType::Paragraph,
                                mem::take(&mut run),
                                AttributeMap::new(),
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

fn swallow_wikidot_simple_table_multiline_scored_anchor<'t>(
    elements: &mut Vec<Element<'t>>,
) {
    let mut i = 0;
    while i + 1 < elements.len() {
        let is_simple_table = matches!(
            &elements[i],
            Element::Table(table) if table.table_type == TableType::Simple
        );
        if !is_simple_table {
            i += 1;
            continue;
        }
        // Case 1: bare inline elements directly after the simple table.
        if matches!(
            &elements[i + 1],
            Element::Partial(PartialElement::InlineAnchorOpen(attributes, _))
                if attributes.get().contains_key(WIKIDOT_SCORE_ANCHOR_ATTRIBUTE)
        ) {
            let mut first_br = None;
            let mut close_idx = None;
            for (k, el) in elements.iter().enumerate().skip(i + 2) {
                if !el.paragraph_safe() {
                    break;
                }
                if first_br.is_none() && matches!(el, Element::LineBreak) {
                    first_br = Some(k);
                } else if matches!(
                    el,
                    Element::Partial(PartialElement::InlineAnchorClose(_))
                ) {
                    if first_br.is_some() {
                        close_idx = Some(k);
                    }
                    break;
                }
            }
            if let (Some(br_idx), Some(c_idx)) = (first_br, close_idx) {
                elements.remove(c_idx);
                elements.drain((i + 1)..=br_idx);
                i += 1;
                continue;
            }
        }
        // Case 2: paragraph starting with multiline scored anchor after simple table.
        if let Element::Container(container) = &elements[i + 1]
            && container.ctype() == ContainerType::Paragraph
            && matches!(
                container.elements().first(),
                Some(Element::Partial(PartialElement::InlineAnchorOpen(
                    attributes,
                    _,
                ))) if attributes.get().contains_key(WIKIDOT_SCORE_ANCHOR_ATTRIBUTE)
            )
        {
            let elems = container.elements();
            let first_br = elems
                .iter()
                .enumerate()
                .skip(1)
                .find_map(|(k, el)| matches!(el, Element::LineBreak).then_some(k));
            let close_idx = first_br.and_then(|br| {
                elems.iter().enumerate().skip(br + 1).find_map(|(k, el)| {
                    matches!(el, Element::Partial(PartialElement::InlineAnchorClose(_)))
                        .then_some(k)
                })
            });
            if let (Some(br_idx), Some(c_idx)) = (first_br, close_idx)
                && let Element::Container(mut container) = elements.remove(i + 1)
            {
                let inner = container.elements_mut();
                inner.remove(c_idx);
                inner.drain(0..=br_idx);
                let tail = std::mem::take(inner);
                elements.splice((i + 1)..(i + 1), tail);
                i += 1;
                continue;
            }
        }
        i += 1;
    }
}

fn split_scored_anchor_after_blank_anchor<'t>(elements: &mut Vec<Element<'t>>) {
    let mut index = 0;
    while index < elements.len() {
        let split_points = match &elements[index] {
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph =>
            {
                let mut points = Vec::new();
                let mut anchor_scored_stack: Vec<bool> = Vec::new();
                let mut span_scored_stack: Vec<bool> = Vec::new();
                let mut prev_unscored_anchor_close = false;
                let mut prev_unscored_span_close = false;
                let mut prev_unscored_span_blank: Option<usize> = None;
                for (pos, item) in container.elements().iter().enumerate() {
                    match item {
                        Element::Partial(PartialElement::InlineAnchorOpen(
                            attributes,
                            _,
                        )) => {
                            let scored = attributes
                                .get()
                                .contains_key(WIKIDOT_SCORE_ANCHOR_ATTRIBUTE);
                            let after_blank = attributes.get().contains_key(
                                WIKIDOT_SCORE_ANCHOR_AFTER_ANCHOR_BLANK_ATTRIBUTE,
                            );
                            if scored && after_blank && prev_unscored_anchor_close {
                                points.push((pos, None));
                            }
                            anchor_scored_stack.push(scored);
                            prev_unscored_anchor_close = false;
                            prev_unscored_span_close = false;
                            prev_unscored_span_blank = None;
                        }
                        Element::Partial(PartialElement::InlineAnchorClose(_)) => {
                            let closed_scored =
                                anchor_scored_stack.pop().unwrap_or(false);
                            prev_unscored_anchor_close = !closed_scored;
                            prev_unscored_span_close = false;
                            prev_unscored_span_blank = None;
                        }
                        Element::Partial(PartialElement::InlineSpanOpen(
                            attributes,
                            ..,
                        )) => {
                            let scored =
                                attributes.get().contains_key("data-ftml-score-span");
                            if scored && prev_unscored_span_blank.is_some() {
                                points.push((pos, prev_unscored_span_blank));
                            }
                            span_scored_stack.push(scored);
                            prev_unscored_anchor_close = false;
                            prev_unscored_span_close = false;
                            prev_unscored_span_blank = None;
                        }
                        Element::Partial(PartialElement::InlineSpanClose(_)) => {
                            let closed_scored = span_scored_stack.pop().unwrap_or(false);
                            prev_unscored_span_close = !closed_scored;
                            prev_unscored_span_blank = None;
                            prev_unscored_anchor_close = false;
                        }
                        Element::Text(text) if text == "\n\n" => {
                            if prev_unscored_span_close {
                                prev_unscored_span_blank = Some(pos);
                            }
                        }
                        Element::Text(text) if text.trim().is_empty() => {}
                        _ => {
                            prev_unscored_anchor_close = false;
                            prev_unscored_span_close = false;
                            prev_unscored_span_blank = None;
                        }
                    }
                }
                points
            }
            _ => Vec::new(),
        };
        if split_points.is_empty() {
            index += 1;
            continue;
        }
        let Element::Container(mut container) = elements.remove(index) else {
            unreachable!();
        };
        let attributes = container.attributes().clone();
        let mut remaining = mem::take(container.elements_mut());
        let mut chunks = Vec::with_capacity(split_points.len() + 1);
        for (point, drop_sep) in split_points.into_iter().rev() {
            let tail = remaining.split_off(point);
            if let Some(sep_pos) = drop_sep
                && sep_pos < remaining.len()
            {
                remaining.remove(sep_pos);
            }
            chunks.push(Element::Container(Container::new(
                ContainerType::Paragraph,
                tail,
                attributes.clone(),
            )));
        }
        chunks.push(Element::Container(Container::new(
            ContainerType::Paragraph,
            remaining,
            attributes,
        )));
        chunks.reverse();
        let width = chunks.len();
        elements.splice(index..index, chunks);
        index += width;
    }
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
    let mut output = Vec::with_capacity(elements.len());
    let mut paragraph_group: Option<ParagraphGroup<'t>> = None;
    let mut previous_scored_close = false;
    let mut bare_scored_span_close_after_list = false;
    let mut trim_break_after_scored_anchor_div = false;
    let mut previous_heading_collapsible_tail = false;
    let mut previous_was_aligned_image = false;
    let mut pending: Vec<Element<'t>> = Vec::new();
    // Tail shape of a span-content format pair that closed beyond the
    // explicit list just processed (spanin family); consumed by the next
    // root paragraph.
    let mut list_close_tail: Option<SpanListCloseTail> = None;
    // Tail shape of a stopped underline/strikethrough pair that closed
    // beyond the explicit list just processed; consumed by the next root
    // paragraph like the spanin tail above.
    let mut understrike_list_close_tail: Option<SpanListCloseTail> = None;
    // Tail shape of a span/size scope inside a format pair that closed
    // beyond the explicit list just processed (inverse strong-x shape);
    // consumed by the next root paragraph like the tails above.
    let mut label_list_close_tail: Option<SpanListCloseTail> = None;
    // Whether the explicit list just appended to `output` carries an
    // inline span/size scope close inside its items (item 84(e)); the
    // pending tail of a rejected pair drops its separator break only then.
    // Recorded from the raw (pre-lowering) element: lowering resolves the
    // close partial into a scope container.
    let mut scope_closed_in_last_list = false;
    // Sptail blank-gap companion of a stopped fold tail, recorded from the
    // raw list element alongside the tail marks below: the gap after the
    // stopped pair's closer held a blank line. Read by the second-list gate
    // and the paragraph arm; cleared wherever the tail marks are cleared.
    let mut stopped_tail_blank = false;
    // Sptail blank-gap spanin tail, recorded the same way: a bold/italics
    // pair crossed the list and the gap after its closer held a blank line.
    // Single-shot like the tail marks: the paragraph arm consumes it, the
    // list arms overwrite it.
    let mut span_blank_armed = false;

    let mut iter = mem::take(elements).into_iter().peekable();
    while let Some(mut element) = iter.next() {
        let is_paragraph = matches!(
            &element,
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
        );
        let treat_aligned_image_as_block = is_wikidot_aligned_image(&element)
            && (active.has_active_scope()
                || paragraph_group.is_some()
                || pending.iter().any(contains_inline_scope_control));
        if !is_paragraph && element.paragraph_safe() && !treat_aligned_image_as_block {
            pending.push(element);
            continue;
        }
        // Sptail post-list tail evidence, captured before the pending flush
        // below takes `pending` and appends to `output`.
        let pending_had_content = pending_tail_has_content(pending.as_slice());
        let pending_has_visible_size_content =
            pending.iter().any(element_has_visible_size_content);
        let pending_has_no_scope_close = !pending.iter().any(is_scope_close_partial);
        let pending_trailing_blank = pending.last().is_some_and(|tail| {
            matches!(tail, Element::Text(text) if text.trim().is_empty() && text.contains('\n'))
        });
        let post_list_position = output_ends_with_explicit_list(&output);
        let tail_scope_open = active.has_span_or_size_scope();
        let pending_closes_scored_span_after_list = post_list_position
            && pending.iter().all(|el| {
                matches!(
                    el,
                    Element::LineBreak
                        | Element::LineBreaks(_)
                        | Element::Partial(PartialElement::InlineSpanClose(_))
                ) || matches!(el, Element::Text(text) if text.trim().is_empty())
            })
            && pending.iter().any(|el| {
                matches!(el, Element::Partial(PartialElement::InlineSpanClose(_)))
            })
            && active
                .iter_active_rev()
                .any(|scope| scope.kind == ScopeKind::Span && scope.scored);
        let pending_closes_scored_anchor_after_blockquote =
            matches!(
                output.last(),
                Some(Element::Container(container))
                    if container.ctype() == ContainerType::Blockquote
            ) && pending.iter().any(|el| {
                matches!(
                    el,
                    Element::Partial(PartialElement::InlineAnchorOpen(attrs, _))
                        if attrs.get().contains_key("data-ftml-score-anchor")
                )
            }) && pending.iter().any(|el| {
                matches!(el, Element::Partial(PartialElement::InlineAnchorClose(_)))
            });
        let pending_closes_scored_anchor_after_footnote = matches!(
            output.as_slice(),
            [.., Element::Anchor { .. }, Element::FootnoteBlock { .. }]
        ) && pending.iter().all(|el| {
            matches!(
                el,
                Element::LineBreak
                    | Element::LineBreaks(_)
                    | Element::Partial(PartialElement::InlineAnchorClose(_))
            ) || matches!(el, Element::Text(text) if text.trim().is_empty())
        }) && pending.iter().any(
            |el| matches!(el, Element::Partial(PartialElement::InlineAnchorClose(_))),
        );
        let pending_flush = flush_root_pending(
            &mut output,
            &mut paragraph_group,
            &mut pending,
            RootFlushState {
                valid,
                ordinal,
                active,
                trim_next_break,
                bib,
            },
            Some(&element),
            scope_closed_in_last_list,
        );
        let loose_split_paragraph = pending_flush.loose_split_paragraph;
        if pending_flush.flushed {
            previous_scored_close = false;
            bare_scored_span_close_after_list = (pending_closes_scored_span_after_list
                && !active
                    .iter_active_rev()
                    .any(|scope| scope.kind == ScopeKind::Span && scope.scored))
                || ((pending_closes_scored_anchor_after_blockquote
                    || pending_closes_scored_anchor_after_footnote)
                    && !active.has_anchor_scope());
            if pending_has_visible_size_content {
                active.advance_size_empty_raw_unit();
            }
        }
        // Sptail second-list gates: the pending tail was just flushed above;
        // the armed marks still hold the previous list's tail shape (the
        // list match below overwrites them).
        if pending_had_content
            && matches!(
                &element,
                Element::List {
                    wikidot_explicit_block: true,
                    ..
                }
            )
            && output.last().is_some_and(|tail| !is_block_boundary(tail))
        {
            if understrike_list_close_tail == Some(SpanListCloseTail::Fold)
                || (understrike_list_close_tail.is_none() && stopped_tail_blank)
            {
                // Stopped pair's post-list segment followed by a second
                // list: live retires the enclosing scope at the tail and
                // keeps the tail break outside it (`<span>b</span><br><ul>`
                // with bare second-list items); a blank gap drops the break.
                // A blank-classified gap stamps no stopped tail (fr73 spans
                // the span family only), so the companion alone arms the
                // same retire-without-break here. The retired scope also
                // suppresses the separator break the second list's lowering
                // would otherwise synthesize.
                active.retire_span_scopes();
                active.retire_size_scopes();
                active.drop_anchor_scopes();
                if !stopped_tail_blank {
                    output.push(Element::LineBreak);
                }
            } else if span_blank_armed && tail_scope_open && post_list_position {
                // Spanin blank tail followed by a second list: the blank
                // break stays inside the tail scope and the scope continues
                // into the second list.
                push_post_list_blank_break(&mut output);
                span_blank_armed = false;
            } else if list_close_tail.is_none()
                && understrike_list_close_tail.is_none()
                && label_list_close_tail.is_none()
                && !span_blank_armed
                && pending_trailing_blank
                && tail_scope_open
                && post_list_position
            {
                push_post_list_blank_break(&mut output);
            }
        }
        if let Element::Container(container) = &mut element
            && container.ctype() == ContainerType::Paragraph
        {
            // If a blank line immediately follows a completed centered block
            // inside a loose scope (no intervening inline text), consume the
            // post-center segment without emitting extra breaks.
            if !pending_flush.flushed
                && let Some(pos) = active.active_tail
                && active.scopes[pos].loose.post_center_segment
                && !active.scopes[pos].loose.post_center_has_inline_content
            {
                active.scopes[pos].loose.post_center_segment = false;
            }
            scope_closed_in_last_list = false;
            if paragraph_group.is_none() || !previous_scored_close {
                active.sync_chain_to_istack();
            }
            if paragraph_group.is_none()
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
                    output.append(&mut active.copies_from(position));
                } else if active.scored_anchor_after_list_position == Some(position)
                    && matches!(
                        container.elements().first(),
                        Some(Element::Partial(PartialElement::InlineAnchorOpen(..)))
                    )
                    && let Some(Element::Anchor { elements, .. }) = output.last_mut()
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
            // A collapsible body paragraph after a heading-line collapsible
            // head begins live's next chunk: it wraps even though a block
            // frame (not a heading/list/table) precedes it.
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
            if previous_heading_collapsible_tail
                && !collapsible_heading_tail
                && !collapsible_heading_tail_paragraph
                && let Some(wrapper) = active.heading.wrapper.take()
            {
                active.kill_scope(wrapper);
            }
            // Spanin family: the paragraph right after an explicit list that
            // a format pair of the span content closed beyond carries the
            // pair's tail shape from the list element's marker.
            let span_tail = list_close_tail.take();
            if matches!(span_tail, Some(SpanListCloseTail::Break)) {
                while matches!(container.elements().first(), Some(Element::LineBreak)) {
                    container.elements_mut().remove(0);
                }
            }
            let close_only_paragraph = matches!(
                container.elements(),
                [Element::Partial(
                    PartialElement::InlineSpanClose(_)
                        | PartialElement::InlineSizeClose(_)
                )]
            );
            // A close-led paragraph (the scope close opens it, with content
            // after: live `<span><br></span>y`) carries the break tail like
            // a close-only one: bare, with no inserted lead break.
            let close_led_paragraph = matches!(
                container.elements().first(),
                Some(Element::Partial(
                    PartialElement::InlineSpanClose(_)
                        | PartialElement::InlineSizeClose(_)
                ))
            );
            let tail_break = matches!(span_tail, Some(SpanListCloseTail::Break))
                && (close_only_paragraph || close_led_paragraph);
            let tail_bare = matches!(span_tail, Some(SpanListCloseTail::Bare))
                && !close_only_paragraph;
            let tail_lead = matches!(span_tail, Some(SpanListCloseTail::Lead))
                && !close_only_paragraph;
            // pw90 frozen shape (item-21 l2 remainder): the pair's closer is
            // immediately followed by the enclosing span/size close. Live
            // closes the scope right after the pair's post-list segment, so
            // no continuation break is materialised inside the closing
            // segment (`<span><strong>c</strong></span>`).
            let tail_fold = matches!(span_tail, Some(SpanListCloseTail::Fold))
                && close_only_paragraph;
            // Inverse strong-x tail: the following paragraph renders bare
            // (with a leading break for the `Break` shape; see the insert
            // below). The spanin `Break` gate above keys on a close-only
            // paragraph; this shape's paragraph is the text line that
            // follows the pair close, so it is gated only on the marker.
            let label_tail = label_list_close_tail.take();
            let label_break = matches!(label_tail, Some(SpanListCloseTail::Break));
            let label_bare = matches!(label_tail, Some(SpanListCloseTail::Bare));
            // Stopped underline/strikethrough tail: the after-list content
            // renders bare, outside the inline scope (live `b<br>` / `<br>`
            // after the list, with no scope tags).
            let understrike_tail = understrike_list_close_tail.take();
            let understrike_break =
                matches!(understrike_tail, Some(SpanListCloseTail::Break));
            let understrike_bare =
                matches!(understrike_tail, Some(SpanListCloseTail::Bare));
            let understrike_lead =
                matches!(understrike_tail, Some(SpanListCloseTail::Lead));
            // Fold shape: the stopped pair's post-list segment has content
            // (live closes the scope at the pair's close marker, right after
            // it). The pending post-list run is flushed into the still-open
            // scope before this retirement runs, so the segment renders
            // inside the scope; the after-list paragraph retires it and
            // renders bare (no scope tags, no paragraph wrapper). Fires for
            // close-only after-list paragraphs too — live closes the scope
            // there as well.
            let understrike_fold =
                matches!(understrike_tail, Some(SpanListCloseTail::Fold));
            // Sptail: a blank-separated fold tail wraps a following content
            // paragraph (live `<span>b</span><p>z<br></p>`); other folds
            // stay bare, and close-only paragraphs always do (an empty
            // wrapped group must never materialise a `<p></p>`).
            let understrike_fold_bare =
                understrike_fold && (!stopped_tail_blank || close_only_paragraph);
            if understrike_break
                || understrike_bare
                || understrike_fold
                || understrike_lead
            {
                active.retire_span_scopes();
                active.retire_size_scopes();
                active.drop_anchor_scopes();
                // Like the spanin lead insert below: the gap break may
                // already lead the paragraph (pushed directly so a
                // following list keeps it); inserting again doubles it.
                if (understrike_break || understrike_lead)
                    && !matches!(container.elements().first(), Some(Element::LineBreak))
                {
                    container.elements_mut().insert(0, Element::LineBreak);
                }
            }
            // Sptail post-list blank tail (plain span/size with no tail
            // marks, or spanin bold/italics with the blank mark): the
            // pending tail flushed above ends the scope's run with a blank
            // line. Live keeps the blank break inside the tail scope and
            // starts the content after it as a fresh paragraph with the
            // scope reopened; a lone scope close only needs the extra break.
            // Single-shot like the tail marks: consumed every paragraph.
            let span_blank = mem::replace(&mut span_blank_armed, false);
            let blank_tail_split = paragraph_has_scope_close(container)
                && post_list_position
                && tail_scope_open
                && pending_had_content
                && pending_has_no_scope_close
                && (span_blank
                    || pending_trailing_blank
                        && span_tail.is_none()
                        && label_tail.is_none()
                        && understrike_tail.is_none());
            if blank_tail_split {
                push_post_list_blank_break(&mut output);
            }
            let starts_in_scored_span = active.has_scored_scope();
            let starts_in_inline_scope = active.has_active_scope();
            let previous_is_own_chunk_block = collapsible_heading_body
                || previous_heading_collapsible_tail
                || previous_was_aligned_image
                || matches!(
                    output.last(),
                    Some(
                        Element::List { .. }
                            | Element::Table(_)
                            | Element::Collapsible { .. }
                    )
                )
                || matches!(
                    output.last(),
                    Some(Element::Container(container))
                        if matches!(
                            container.ctype(),
                            ContainerType::Header(_)
                                | ContainerType::Blockquote
                                | ContainerType::Align(_)
                                | ContainerType::Note
                        )
                );
            let reopens_paragraph_after_separator = starts_in_inline_scope
                && output.last().is_some_and(|element| {
                    matches!(
                        element,
                        Element::HorizontalRule
                            | Element::ClearFloat(_)
                            | Element::Module(_)
                            | Element::Style(_)
                    ) || is_wikidot_clear_float_div(element)
                        || element.is_content_separator()
                });
            let follows_table =
                matches!(
                    output.last(),
                    Some(
                        Element::Table(_)
                            | Element::BibliographyBlock { .. }
                            | Element::List { .. }
                    )
                ) || (matches!(output.last(), Some(Element::DefinitionList(_)))
                    && active
                        .anchor_position()
                        .is_some_and(|position| !active.scope_is_scored(position)));
            if (empty_footnote_tail_bare || label_break || tail_lead)
                && !output.is_empty()
                && paragraph_group.is_none()
            {
                if !matches!(container.elements().first(), Some(Element::LineBreak)) {
                    container.elements_mut().insert(0, Element::LineBreak);
                }
            } else if starts_in_inline_scope
                && !loose_split_paragraph
                && !collapsible_heading_tail
                && !reopens_paragraph_after_separator
                && (!follows_table || tail_break)
                && !tail_bare
                && !tail_fold
                && !blank_tail_split
                && (!previous_is_own_chunk_block || tail_break)
                && !output.is_empty()
                && paragraph_group.is_none()
                && !(close_only_paragraph
                    && (post_span_ends_with_literal_color_close(&output)
                        || matches!(output.last(), Some(Element::FootnoteBlock { .. }))))
            {
                container.elements_mut().insert(0, Element::LineBreak);
            }
            let continued_from_paragraph =
                paragraph_group.is_some() || previous_is_own_chunk_block;
            let trailing_aligned_image_id_spans =
                if previous_was_aligned_image && close_only_paragraph {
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
                && iter.peek().is_some_and(is_wikidot_aligned_image);
            active.leading_space_moves_out = false;
            let had_elements = !container.elements().is_empty();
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
                        output.last(),
                        Some(Element::Collapsible { .. })
                    ),
                    after_table: matches!(output.last(), Some(Element::Table(_))),
                    after_blockquote: matches!(output.last(), Some(Element::Container(c)) if c.ctype() == ContainerType::Blockquote),
                },
            );
            active.pend_all();
            let is_centered_paragraph = paragraph_attributes.get().contains_key("style");
            let scored_anchor_empty_before_div = !effects.scored_span_closed_anywhere
                && matches!(
                    container.elements().last(),
                    Some(Element::Anchor { elements, .. })
                        if elements.iter().all(|item| {
                            matches!(
                                item,
                                Element::Partial(PartialElement::WikidotEmptyInlineOwner)
                            )
                        })
                )
                && active
                    .anchor_position()
                    .is_some_and(|position| active.scope_is_scored(position))
                && iter.peek().is_some_and(|next| {
                    matches!(
                        next,
                        Element::Code(_)
                            | Element::HorizontalRule
                            | Element::ClearFloat(_)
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
                    iter.peek(),
                    Some(Element::Container(next))
                        if next.ctype() == ContainerType::Div
                );
            let scored_anchor_empty_before_code = scored_anchor_empty_before_div
                && matches!(iter.peek(), Some(Element::Code(_)));
            if scored_anchor_empty_before_div
                && let Some(position) = active.anchor_position()
            {
                active.pop_istack_through_anchor();
                active.kill_from(position);
                if scored_anchor_empty_before_non_div {
                    active.nested_scored_anchor_closers += 1;
                    active.nested_scored_anchor_crossed_block = true;
                }
                if !scored_anchor_empty_before_code {
                    trim_break_after_scored_anchor_div = true;
                }
            }
            let scored_anchor_before_footnote_block = has_footnotes
                && !scored_anchor_empty_before_div
                && matches!(iter.peek(), Some(Element::FootnoteBlock { .. }))
                && matches!(
                    container.elements().last(),
                    Some(Element::Anchor { elements, .. })
                        if elements.iter().all(|item| {
                            matches!(
                                item,
                                Element::Partial(PartialElement::WikidotEmptyInlineOwner)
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
            let scored_close_anchor_before_bibliography = effects
                .scored_span_closed_at_start
                && paragraph_group.is_none()
                && matches!(output.last(), Some(Element::FootnoteBlock { .. }))
                && matches!(iter.peek(), Some(Element::BibliographyBlock { .. }))
                && container.elements().len() == 1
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
            if scored_close_anchor_before_bibliography
                && let Some(position) = active.anchor_position()
            {
                active.pop_istack_through_anchor();
                active.kill_from(position);
            }
            let scored_anchor_after_anchor = effects.scored_anchor_opened_at_start
                && !previous_scored_close
                && paragraph_group.as_ref().is_some_and(|group| {
                    matches!(group.elements.last(), Some(Element::Anchor { .. }))
                });
            let scored_span_after_span = effects.scored_span_opened_at_start
                && !effects.scored_anchor_opened_at_start
                && !previous_scored_close
                && paragraph_group
                    .as_ref()
                    .is_some_and(|group| group.ends_with_plain_span_close);
            let joins_previous = !is_centered_paragraph
                && !scored_anchor_after_anchor
                && !scored_span_after_span
                && (previous_scored_close
                    || effects.scored_span_opened_at_start
                    || effects.scored_span_closed_at_start);

            if !joins_previous {
                flush_paragraph_group(&mut output, &mut paragraph_group, false);
            }
            let scored_span_follows_horizontal_rule = effects.scored_span_opened_at_start
                && paragraph_group.is_none()
                && matches!(output.last(), Some(Element::HorizontalRule));
            let scored_span_follows_div = effects.scored_span_opened_at_start
                && paragraph_group.is_none()
                && matches!(
                    output.last(),
                    Some(Element::Container(container))
                        if container.ctype() == ContainerType::Div
                );
            let scored_anchor_follows_heading = effects.scored_anchor_opened_at_start
                && paragraph_group.is_none()
                && matches!(
                    output.last(),
                    Some(Element::Container(container))
                        if matches!(container.ctype(), ContainerType::Header(_))
                );
            let scored_anchor_follows_footnote_block_ws_break = effects
                .scored_anchor_opened_at_start
                && paragraph_group.is_none()
                && has_footnotes
                && matches!(
                    output.as_slice(),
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
                output.pop();
            }
            let scored_anchor_follows_footnote_block =
                scored_anchor_follows_footnote_block_ws_break
                    || (effects.scored_anchor_opened_at_start
                        && paragraph_group.is_none()
                        && has_footnotes
                        && matches!(
                            output.last(),
                            Some(Element::FootnoteBlock {
                                wikidot_inline_suffix: false,
                                ..
                            })
                        ));
            let scored_close_at_start_bare = effects.scored_span_closed_at_start
                && paragraph_group.is_none()
                && container.elements().is_empty();
            let scored_span_before_note = !starts_in_scored_span
                && active.has_scored_scope()
                && !effects.scored_span_closed_anywhere
                && matches!(
                    iter.peek(),
                    Some(Element::Container(next))
                        if next.ctype() == ContainerType::Note
                );
            let group = paragraph_group.get_or_insert_with(|| ParagraphGroup {
                wrapped: is_centered_paragraph
                    || (!scored_anchor_empty_before_div
                        && !bare_scored_span_close_after_list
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
                            || loose_split_paragraph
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
            if ((effects.saw_empty_inline_owner
                && !active.drop_empty_inline_owner_paragraph)
                || (is_centered_paragraph && had_elements))
                && group.elements.is_empty()
            {
                group
                    .attributes
                    .insert(WIKIDOT_CONTROL_ONLY_PARAGRAPH_MARKER, Cow::Borrowed(""));
            }
            group.ends_with_scored_span = effects.scored_span_at_end;
            group.ends_with_plain_span_close = effects.plain_span_closed_at_end;
            previous_scored_close =
                effects.scored_span_at_end || effects.scored_inner_anchor_join_at_end;
            bare_scored_span_close_after_list = false;
            if paragraph_has_visible_size_content {
                active.advance_size_empty_raw_unit();
            }
            previous_heading_collapsible_tail = collapsible_heading_tail
                || collapsible_heading_tail_paragraph
                || heading_line_ended;
            previous_was_aligned_image = false;
            continue;
        }

        if matches!(
            &element,
            Element::Table(table) if table.table_type == TableType::Advanced
        ) && let Some(group) = paragraph_group.as_mut()
        {
            group.ends_at_advanced_table = true;
        }
        flush_paragraph_group(&mut output, &mut paragraph_group, false);
        if align_head_joins_previous_chunk(&output, &element, active)
            && let Some(position) = active.anchor_position()
        {
            active.kill_from(position);
        }
        strip_redundant_align_head_breaks(&mut element, active);
        let current_is_aligned_image = is_wikidot_aligned_image(&element)
            || is_wikidot_reopened_heading_image_div(&element);
        if previous_was_aligned_image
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
        // Arm the spanin tail state from a list a span-content format pair
        // closed beyond; any other root element clears it.
        match &mut element {
            Element::List { attributes, .. } => {
                list_close_tail = span_list_close_tail_of(attributes);
                understrike_list_close_tail = understrike_list_close_tail_of(attributes);
                label_list_close_tail = format_label_list_close_tail_of(attributes);
                stopped_tail_blank = understrike_tail_blank_of(attributes);
                span_blank_armed = span_blank_tail_of(attributes);
                scope_closed_in_last_list = active.has_span_or_size_scope()
                    && list_items_close_inline_scope(&element);
            }
            _ => {
                list_close_tail = None;
                understrike_list_close_tail = None;
                label_list_close_tail = None;
                stopped_tail_blank = false;
                span_blank_armed = false;
                scope_closed_in_last_list = false;
            }
        }
        let previous_next_reopen = active.heading.next_is_reopen_collapsible;
        let previous_next_reopen_image = active.heading.next_is_reopen_heading_image;
        let previous_in_reopen_image = active.heading.in_reopen_heading_image;
        active.heading.next_is_reopen_collapsible = is_wikidot_heading(&element)
            && iter.peek().is_some_and(is_wikidot_reopen_collapsible_frame);
        active.heading.next_is_reopen_heading_image = is_wikidot_heading(&element)
            && iter
                .peek()
                .is_some_and(is_wikidot_reopened_heading_image_div);
        active.heading.in_reopen_heading_image =
            is_wikidot_reopened_heading_image_div(&element);
        if active.has_active_scope()
            && matches!(
                output.last(),
                Some(Element::Container(prev))
                    if prev.ctype() == ContainerType::Paragraph
                        && prev
                            .attributes()
                            .get()
                            .contains_key(WIKIDOT_CENTERED_RUN_PARAGRAPH_MARKER)
            )
            && let Element::Collapsible { elements, .. } = &mut element
            && !matches!(
                elements.first(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            )
        {
            elements.insert(
                0,
                Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap()),
            );
        }
        let prev_needs_id_span_sep = match output.last() {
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
            output.push(Element::Container(Container::new(
                ContainerType::Paragraph,
                wrap_scope_elements(&id_spans, Vec::new()),
                AttributeMap::new(),
            )));
        }
        let is_bottom_hide_link = matches!(
            &element,
            Element::WikidotBlockFrame {
                attributes,
                collapsible_link: Some(_),
                ..
            } if attributes
                .get()
                .get("class")
                .is_some_and(|c| c.as_ref() == "collapsible-block-unfolded-link")
        );
        let is_bare_span_close_after_explicit_list = matches!(
            &element,
            Element::Partial(PartialElement::InlineSpanClose(_))
        ) && matches!(
            output.last(),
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
                    output.last(),
                    Some(Element::Collapsible { .. })
                ),
                after_table: matches!(output.last(), Some(Element::Table(_))),
                after_blockquote: matches!(output.last(), Some(Element::Container(c)) if c.ctype() == ContainerType::Blockquote),
            },
        );
        active.heading.next_is_reopen_collapsible = previous_next_reopen;
        active.heading.next_is_reopen_heading_image = previous_next_reopen_image;
        active.heading.in_reopen_heading_image = previous_in_reopen_image;
        if is_explicit_block_list {
            fold_scope_break_unit(&mut output, &mut sequence);
        }
        if matches!(
            output.last(),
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
        append_root_sequence(&mut output, &mut sequence, scope_continues);
        if previous_heading_collapsible_tail
            && is_bottom_hide_link
            && let Some(wrapper) = active.heading.wrapper.take()
        {
            active.kill_scope(wrapper);
        }
        if trim_break_after_scored_anchor_div {
            trim_break_after_scored_anchor_div = false;
            *trim_next_break = true;
        }
        if current_is_aligned_image {
            active.advance_size_empty_raw_unit();
        }
        previous_scored_close = false;
        bare_scored_span_close_after_list =
            is_bare_span_close_after_explicit_list && seq_effects.scored_span_at_end;
        previous_heading_collapsible_tail = false;
        previous_was_aligned_image = current_is_aligned_image;
    }

    flush_root_pending(
        &mut output,
        &mut paragraph_group,
        &mut pending,
        RootFlushState {
            valid,
            ordinal,
            active,
            trim_next_break,
            bib,
        },
        None,
        scope_closed_in_last_list,
    );
    flush_paragraph_group(&mut output, &mut paragraph_group, false);
    top_up_crossing_anchor_color_breaks(&mut output);
    *elements = output;
}

fn top_up_crossing_anchor_color_breaks<'t>(output: &mut [Element<'t>]) {
    let Some(last) = output.last_mut() else {
        return;
    };
    let Element::Color { elements, .. } = last else {
        return;
    };
    if !elements.iter().any(tree_contains_anchor_element) {
        return;
    }
    for _ in count_trailing_breaks(elements)..2 {
        elements.push(Element::LineBreak);
    }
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
            Some(Element::Color { elements, .. })
            | Some(Element::Anchor { elements, .. }) => {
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
        Element::Color { elements, .. } | Element::Anchor { elements, .. } => elements
            .last()
            .is_some_and(|last| deep_tail_is_break_unit(last, chain)),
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
                Element::Partial(PartialElement::WikidotEmptyInlineOwner)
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
        Some(Element::Anchor { elements, .. } | Element::Color { elements, .. }) => {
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
            output.push(Element::Container(Container::new(
                ContainerType::Paragraph,
                vec![chunk],
                AttributeMap::new(),
            )));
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

#[inline(never)]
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
        None => active.has_span_or_size_scope(),
    };
    let drop_breaks = if !surviving_span_or_size {
        true
    } else if let Some(top_pos) = active.active_tail {
        let top = &active.scopes[top_pos];
        !top.scored
            && matches!(top.kind, ScopeKind::Span | ScopeKind::Size)
            && top.loose.lead == Some(LooseLeadKind::OtherBlock)
            && !top.loose.had_inline_content
            && !top.loose.had_horiz
            && !top.loose.had_nested_block
            && !top.loose.post_center_segment
    } else {
        false
    };
    if drop_breaks {
        container.elements_mut().remove(0);
    }
}

#[inline(never)]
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

#[inline(never)]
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
    flush_paragraph_group(output, paragraph_group, keep_trailing_space);
    if !(at_explicit_list && pending_has_format) {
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
            after_blockquote: matches!(output.last(), Some(Element::Container(c)) if c.ctype() == ContainerType::Blockquote),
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
        sequence = vec![Element::Container(Container::new(
            ContainerType::Paragraph,
            sequence,
            AttributeMap::new(),
        ))];
        // fw92: live never styles a bare-marker head with the anchor scope
        // (`a-table-cross-align` is `<p>**<br></p>`); span/size stay applied.
        if pending_is_marker_run {
            strip_anchor_containers(&mut sequence);
        }
    }
    if scope_open_at_start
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
            sequence = vec![Element::Container(Container::new(
                ContainerType::Paragraph,
                sequence,
                AttributeMap::new(),
            ))];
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
                sequence = vec![Element::Container(Container::new(
                    ContainerType::Paragraph,
                    sequence,
                    AttributeMap::new(),
                ))];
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
        sequence = vec![Element::Container(Container::new(
            ContainerType::Paragraph,
            sequence,
            AttributeMap::new(),
        ))];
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
    if at_explicit_list
        && pending_has_format
        && sequence_has_inline_content(&sequence)
        && sequence.iter().all(Element::paragraph_safe)
        && formed_chunk_wraps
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
            sequence = vec![Element::Container(Container::new(
                ContainerType::Paragraph,
                sequence,
                AttributeMap::new(),
            ))];
        }
    }
    let scope_continues =
        scope_before.is_some() && scope_before == active.outer_active_position();
    append_root_sequence(output, &mut sequence, scope_continues);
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
        Some(Element::Color { elements, .. }) => strip_leading_line_break(elements),
        _ => false,
    }
}

fn sequence_has_formed_format(elements: &[Element<'_>]) -> bool {
    elements.iter().any(|element| match element {
        Element::Container(container) => {
            (format_kind_of(container.ctype()).is_some() && !stopped_pre_segment(element))
                || sequence_has_formed_format(container.elements())
        }
        Element::Color { elements, .. } => sequence_has_formed_format(elements),
        Element::Anchor { elements, .. } => sequence_has_formed_format(elements),
        _ => false,
    })
}

/// Unwraps every anchor container in place, splicing its children: live
/// never styles a bare-marker pre-list head with the anchor scope. Only the
/// stamped container goes; scope state is untouched, so items, tails, and
/// the scope close itself lower exactly as before.
fn strip_anchor_containers(elements: &mut Vec<Element<'_>>) {
    let mut index = 0;
    while index < elements.len() {
        if matches!(elements[index], Element::Anchor { .. }) {
            let Element::Anchor {
                elements: mut inner,
                ..
            } = mem::replace(&mut elements[index], Element::LineBreak)
            else {
                unreachable!()
            };
            strip_anchor_containers(&mut inner);
            let count = inner.len();
            elements.splice(index..=index, inner);
            index += count;
        } else {
            match &mut elements[index] {
                Element::Container(container) => {
                    strip_anchor_containers(container.elements_mut());
                }
                Element::Color { elements, .. } => strip_anchor_containers(elements),
                _ => {}
            }
            index += 1;
        }
    }
}

fn sequence_has_content(elements: &[Element<'_>]) -> bool {
    elements.iter().any(|element| match element {
        Element::LineBreak | Element::LineBreaks(_) => false,
        Element::Container(container) => sequence_has_content(container.elements()),
        Element::Color { elements, .. } => sequence_has_content(elements),
        Element::Text(text) => !text.is_empty(),
        _ => true,
    })
}

/// Whether the pending sequence contains an inline-format segment produced
/// by segmentation (a format-kind container: bold/italics/underline/
/// superscript/subscript/strikethrough/monospace, or a `Color` segment).
/// That is the shape every segmentation-produced inline chunk has in
/// pending: live re-wraps it in a paragraph when the containing chunk was
/// cut by an explicit list (the frozen pre-list segment family), while
/// ordinary inline content parked at a root boundary (an image, bare
/// text/link before a block) stays bare. A `Color` element itself counts:
/// segmentation emits it as a leaf segment (`format_explicit_list_segments`
/// splits `Element::Color` around the list), so without counting it the
/// color pre-list segment never qualified for the wrap (item 90(ii)).
fn sequence_contains_format_container(elements: &[Element<'_>]) -> bool {
    elements.iter().any(|element| match element {
        Element::Color { .. } => true,
        Element::Container(container) => {
            format_kind_of(container.ctype()).is_some()
                || sequence_contains_format_container(container.elements())
        }
        Element::Anchor { elements, .. } => sequence_contains_format_container(elements),
        _ => false,
    })
}

fn sequence_has_chunk_prefix_marker(elements: &[Element<'_>]) -> bool {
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

fn sequence_has_inline_content(elements: &[Element<'_>]) -> bool {
    elements.iter().any(|element| match element {
        Element::LineBreak | Element::LineBreaks(_) | Element::Partial(_) => false,
        Element::Container(container) => !container.elements().is_empty(),
        Element::Color { elements, .. } => !elements.is_empty(),
        _ => true,
    })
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
                return false;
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
                    Element::Color { elements, .. } => elements,
                    _ => return false,
                };
                let is_break_or_empty_owner = |element: &Element<'_>| {
                    matches!(
                        element,
                        Element::LineBreak
                            | Element::LineBreaks(_)
                            | Element::Partial(PartialElement::WikidotEmptyInlineOwner)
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
        Element::Color { elements, .. } => elements,
        _ => return false,
    };
    let is_break_or_empty_owner = |element: &Element<'_>| {
        matches!(
            element,
            Element::LineBreak
                | Element::LineBreaks(_)
                | Element::Partial(PartialElement::WikidotEmptyInlineOwner)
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
        Element::Anchor { elements, .. } | Element::Color { elements, .. } => elements,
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
        && children[..list_index].iter().all(prelist_inline_element)
        && sequence_contains_format_container(&children[..list_index])
        && sequence_has_inline_content(&children[..list_index])
        && !initem_close_segment
    {
        let mut chunk: Vec<Element<'t>> = children.drain(..list_index).collect();
        if let Some(last) = chunk.last_mut() {
            trim_prelist_scope_tail_space(last);
        }
        children.insert(
            0,
            Element::Container(Container::new(
                ContainerType::Paragraph,
                chunk,
                AttributeMap::new(),
            )),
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
        Element::Container(c) => Vec::from(c),
        Element::Color { elements, .. } | Element::Anchor { elements, .. } => elements,
        _ => return Ok(()),
    };
    let prev_children = match previous {
        Element::Container(c) => c.elements_mut(),
        Element::Color { elements, .. } | Element::Anchor { elements, .. } => elements,
        _ => return Ok(()),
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
        output.push(Element::Container(Container::new(
            ContainerType::Paragraph,
            elements,
            attributes,
        )));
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
    after_blockquote: bool,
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
        after_blockquote,
    } = flags;
    split_code_children_of_format_containers(elements);
    let mut output = Vec::with_capacity(elements.len());
    let mut run = Vec::new();
    let mut run_has_content = false;
    // A block-boundary element passed through this call: everything
    // after it is a fresh block-level chunk, not inline flow. Live
    // renders no seam space in that chunk. A table instead continues
    // inline flow after its fostered cell content (live keeps the
    // seam space).
    let mut saw_table_block = false;
    let mut stopped_anchor_commit = false;
    let mut saw_block = bare_root;
    let mut effects = SequenceEffects::default();
    let mut last_run_outer_scope = RunMergeState::default();
    let mut preserve_space_before_footnote = false;
    let mut opened_unscored_in_sequence = false;
    let mut prev_plain_span_close = false;

    let mut source = mem::take(elements).into_iter().peekable();
    while let Some(mut element) = source.next() {
        let html_line_boundary = match &mut element {
            Element::Html { attributes, .. } => {
                attributes.remove(WIKIDOT_HTML_CROSSED_INLINE_MARKER);
                attributes
                    .remove(WIKIDOT_HTML_LINE_BOUNDARY_MARKER)
                    .is_some()
            }
            _ => false,
        };
        if matches!(element, Element::List { .. }) {
            active.list_crossing.last_list_ordinal = *ordinal;
        }
        if effects.scored_span_closed_anywhere
            && !matches!(
                element,
                Element::LineBreak
                    | Element::LineBreaks(_)
                    | Element::Partial(PartialElement::WikidotEmptyInlineOwner)
                    | Element::Partial(PartialElement::InlineSpanClose(_))
            )
            && !(matches!(
                element,
                Element::Partial(PartialElement::InlineAnchorClose(_))
            ) && active.nested_scored_inner_anchor_closers > 0
                && valid.contains(ordinal))
        {
            effects.scored_span_content_after = true;
        }
        if effects.scored_inner_anchor_closed
            && !matches!(
                element,
                Element::LineBreak
                    | Element::LineBreaks(_)
                    | Element::Partial(PartialElement::WikidotEmptyInlineOwner)
                    | Element::Partial(PartialElement::InlineSpanClose(_))
            )
        {
            effects.scored_inner_anchor_content_after = true;
        }
        if effects.plain_span_closed_at_end
            && !matches!(
                element,
                Element::LineBreak
                    | Element::LineBreaks(_)
                    | Element::Partial(PartialElement::WikidotEmptyInlineOwner)
            )
        {
            effects.plain_span_closed_at_end = false;
        }
        if prev_plain_span_close
            && !matches!(
                element,
                Element::LineBreak
                    | Element::LineBreaks(_)
                    | Element::Partial(PartialElement::InlineSpanOpen(..))
            )
        {
            prev_plain_span_close = false;
        }
        if mem::take(&mut active.leading_space_moves_out) {
            let floor = active.innermost_scope_keeping_leading_space();
            let starts_with_space = matches!(
                &element,
                Element::Text(text) if text.starts_with([' ', '\t'])
            );
            if starts_with_space {
                let Element::Text(text) = mem::replace(&mut element, Element::LineBreak)
                else {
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
                run.push(Element::Text(Cow::Owned(whitespace)));
                flush_run(&mut output, &mut run, active, &mut last_run_outer_scope);
                if let Some(f) = floor {
                    active.scopes[f].next_active = saved_next;
                }
                active.active_tail = saved_tail;
                if remainder.is_empty() {
                    continue;
                }
                element = Element::Text(Cow::Owned(remainder));
            }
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
            preserve_space_before_footnote =
                matches!(source.peek(), Some(Element::Footnote(_)));
            continue;
        }
        if matches!(
            element,
            Element::Partial(PartialElement::WikidotEmptyInlineOwner)
        ) {
            effects.saw_empty_inline_owner = true;
            preserve_space_before_footnote =
                matches!(source.peek(), Some(Element::Footnote(_)))
                    && sequence_starts_with_repeated_list_marker(&output, &run)
                    && sequence_ends_with_space(&output, &run);
            continue;
        }
        if let Element::Partial(PartialElement::InlineSizeOpen(
            style,
            head_source,
            empty_raw_units,
        )) = element
        {
            let at_start = output.is_empty() && run.is_empty();
            flush_run(&mut output, &mut run, active, &mut last_run_outer_scope);
            let current = *ordinal;
            *ordinal += 1;
            if valid.contains(&current) {
                let leading_space =
                    matches!(source.peek(), Some(Element::Text(text)) if text == " ");
                if leading_space {
                    source.next();
                    hoist_span_leading_space(
                        at_start,
                        &mut output,
                        &mut run,
                        active,
                        &mut last_run_outer_scope,
                    );
                }
                let mut attributes = AttributeMap::new();
                attributes.insert("style", style);
                active.push(
                    ScopeKind::Size,
                    ScopeWrapper::Container {
                        ctype: ContainerType::Size,
                        attributes,
                    },
                    false,
                );
                if let Some(tail) = active.active_tail {
                    active.scopes[tail].empty_raw_remaining_units = empty_raw_units;
                }
                active.record_open_instance(current);
                emit_align_led_loose_opener_breaks(
                    &output,
                    &mut source,
                    &mut run,
                    active,
                );
            } else if !head_source.is_empty() {
                run.push(Element::Text(head_source));
                run_has_content = true;
            }
            continue;
        }
        if let Element::Partial(PartialElement::InlineSizeClose(close_source)) = element {
            let resolved = active.resolve_close(*ordinal, InlineTag::Span);
            let empty = !resolved
                .is_some_and(|position| active.scope_has_content(position))
                && run.is_empty();
            let trailing_space =
                matches!(run.last(), Some(Element::Text(text)) if text == " ");
            let trailing_break = matches!(run.last(), Some(Element::LineBreak));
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
                continue;
            }
            let current = *ordinal;
            *ordinal += 1;
            if valid.contains(&current) {
                if trailing_space {
                    run.pop();
                }
                flush_close_run(
                    &mut output,
                    &mut run,
                    active,
                    &mut last_run_outer_scope,
                    &mut run_has_content,
                );
                let hoisted_trailing_space =
                    matches!(output.last(), Some(Element::Text(text)) if text == " ");
                let (last_is_space, rest_ends_with_space, rest_has_content) =
                    match output.split_last() {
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
                    trim_trailing_space(&mut output);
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
                {
                    if source.peek().is_some() {
                        run.push(text!(" "));
                        run_has_content = true;
                        preserve_space_before_footnote |=
                            matches!(source.peek(), Some(Element::Footnote(_)));
                    } else if active.hoist_trailing_space_at_end {
                        active.hoisted_trailing_space_out = true;
                    }
                }
                if trailing_break
                    && !next_starts_with_space
                    && !next_is_break
                    && !empty
                    && source.peek().is_some()
                    && (!saw_block || saw_table_block)
                {
                    output.push(text!(" "));
                }
            } else {
                if !close_source.trim().is_empty() {
                    run_has_content = true;
                }
                run.push(Element::Text(close_source));
            }
            continue;
        }
        if let Element::Footnote(reference) = &element {
            if matches!(run.last(), Some(Element::LineBreak))
                && sequence_starts_with_repeated_list_marker(&output, &run)
            {
                run.pop();
            }
            if preserve_space_before_footnote || reference.preserve_preceding_space {
                preserve_space_before_footnote = false;
            } else {
                trim_one_trailing_text_space(&mut run);
            }
        }
        if active.has_active_scope()
            && let Element::Collapsible {
                wikidot_label_spans,
                ..
            } = &mut element
        {
            *wikidot_label_spans = active.wikidot_collapsible_label_spans();
        }
        if active.has_active_scope()
            && let Element::FootnoteBlock {
                wikidot_wrappers, ..
            } = &mut element
        {
            *wikidot_wrappers = active.bibliography_wrappers();
        }
        if let Element::Partial(PartialElement::InlineSpanOpen(
            mut attributes,
            head_source,
            body_separator,
        )) = element
        {
            let at_start = output.is_empty() && run.is_empty();
            let scored = attributes.remove("data-ftml-score-span").is_some();
            let keep_preceding_break = attributes
                .remove(WIKIDOT_SCORE_KEEP_PRECEDING_BREAK_ATTRIBUTE)
                .is_some();
            let definition_term_nested = attributes
                .remove(WIKIDOT_DEFINITION_TERM_NESTED_SPAN_MARKER)
                .is_some();
            let _ = attributes
                .remove(WIKIDOT_SCORE_SPAN_UNWRAPPED_ATTRIBUTE)
                .is_some();
            let keep_breaks_after_plain_span = prev_plain_span_close
                && run.iter().all(|item| {
                    matches!(item, Element::LineBreak | Element::LineBreaks(_))
                });
            prev_plain_span_close = false;
            if scored && !keep_breaks_after_plain_span {
                let mut popped = false;
                while matches!(
                    run.last(),
                    Some(Element::LineBreak | Element::LineBreaks(_))
                ) {
                    run.pop();
                    popped = true;
                }
                if keep_preceding_break && popped {
                    run.push(Element::LineBreak);
                }
            }
            flush_run(&mut output, &mut run, active, &mut last_run_outer_scope);
            let current = *ordinal;
            *ordinal += 1;
            if valid.contains(&current) {
                if body_separator {
                    run.push(text!(" "));
                    flush_run(&mut output, &mut run, active, &mut last_run_outer_scope);
                }
                let leading_space =
                    matches!(source.peek(), Some(Element::Text(text)) if text == " ");
                if leading_space {
                    source.next();
                    if !scored {
                        hoist_span_leading_space(
                            at_start,
                            &mut output,
                            &mut run,
                            active,
                            &mut last_run_outer_scope,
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
                if definition_term_nested && let Some(tail) = active.active_tail {
                    active.scopes[tail].definition_term_nested = true;
                }
                active.record_open_instance(current);
                if scored {
                    effects.scored_span_opened_at_start |=
                        at_start && !opened_unscored_in_sequence;
                    *trim_next_break = true;
                } else {
                    opened_unscored_in_sequence = true;
                    if !body_separator {
                        emit_align_led_loose_opener_breaks(
                            &output,
                            &mut source,
                            &mut run,
                            active,
                        );
                    }
                }
            } else if !scored && !head_source.is_empty() {
                run.push(Element::Text(head_source));
                run_has_content = true;
            }
            continue;
        }
        if let Element::Partial(PartialElement::InlineSpanClose(close_source)) = element {
            let current = *ordinal;
            *ordinal += 1;
            if !valid.contains(&current) {
                if !close_source.trim().is_empty() {
                    run_has_content = true;
                }
                run.push(Element::Text(close_source));
                continue;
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
                continue;
            }
            let outer_scored_span_close =
                resolved.is_none() && active.nested_scored_span_closers > 0;
            if outer_scored_span_close {
                active.nested_scored_span_closers -= 1;
            }
            let scored = resolved
                .is_some_and(|position| active.scope_is_scored(position))
                || outer_scored_span_close;
            let closed_at_start = output.is_empty() && run.is_empty();
            let empty = !resolved
                .is_some_and(|position| active.scope_has_content(position))
                && run.is_empty();
            let empty_id_attributes = if empty || closed_at_start {
                resolved.and_then(|position| {
                    let scope = &active.scopes[position];
                    match &scope.wrapper {
                        ScopeWrapper::Container {
                            ctype: ContainerType::Span,
                            attributes,
                        } if attributes.get().contains_key("id") => {
                            let mut attributes = attributes.clone();
                            attributes.insert(
                                WIKIDOT_RETAIN_EMPTY_SPAN_MARKER,
                                Cow::Borrowed(""),
                            );
                            Some(attributes)
                        }
                        _ => None,
                    }
                })
            } else {
                None
            };
            let trailing_space =
                !scored && matches!(run.last(), Some(Element::Text(text)) if text == " ");
            let trailing_break =
                !scored && matches!(run.last(), Some(Element::LineBreak));
            let next_starts_with_space = matches!(
                source.peek(),
                Some(Element::Text(text)) if text.starts_with(' ')
            );
            if resolved.is_some_and(|position| active.has_anchor_above(position)) {
                active.pop_istack_through_anchor();
                continue;
            }
            if scored {
                while matches!(
                    run.last(),
                    Some(Element::LineBreak | Element::LineBreaks(_))
                ) {
                    run.pop();
                }
            } else if trailing_space && next_starts_with_space {
                run.pop();
            }
            flush_close_run(
                &mut output,
                &mut run,
                active,
                &mut last_run_outer_scope,
                &mut run_has_content,
            );
            let preserve_empty_owner_space = empty
                && !scored
                && matches!(source.peek(), Some(Element::Footnote(_)))
                && sequence_starts_with_repeated_list_marker(&output, &run)
                && sequence_ends_with_space(&output, &run);
            let hoisted_trailing_space =
                matches!(output.last(), Some(Element::Text(text)) if text == " ");
            let (last_is_space, rest_ends_with_space, rest_has_content) =
                match output.split_last() {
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
                trim_trailing_space(&mut output);
            }
            if !(preserve_empty_owner_space || empty && scored)
                && !keep_empty_space
                && !retain_empty_span
            {
                trim_trailing_space(&mut output);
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
            {
                if source.peek().is_some() {
                    output.push(text!(" "));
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
                && source.peek().is_some()
                && (!saw_block || saw_table_block)
            {
                output.push(text!(" "));
            }
            if scored {
                effects.scored_span_closed = true;
                effects.scored_span_closed_anywhere = true;
                effects.scored_span_closed_at_start |= closed_at_start;
                effects.scored_span_content_after = false;
                *trim_next_break = true;
            } else {
                effects.plain_span_closed_at_end = true;
                prev_plain_span_close = true;
            }
            preserve_space_before_footnote |= preserve_empty_owner_space;
            if let Some(attributes) = empty_id_attributes {
                run.push(Element::Container(Container::new(
                    ContainerType::Span,
                    Vec::new(),
                    attributes,
                )));
                flush_run(&mut output, &mut run, active, &mut last_run_outer_scope);
            }
            continue;
        }
        if let Element::Partial(PartialElement::InlineAnchorOpen(
            mut attributes,
            target,
        )) = element
        {
            if let Some(literal_source) =
                attributes.remove(WIKIDOT_LITERAL_NESTED_ANCHOR_ATTRIBUTE)
            {
                *ordinal += 1;
                if !literal_source.is_empty() {
                    run.push(Element::Text(literal_source));
                    run_has_content = true;
                }
                continue;
            }
            let at_start = output.is_empty() && run.is_empty();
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
            let follows_anchor_break =
                matches!(output.last(), Some(Element::Anchor { .. }))
                    && !run.is_empty()
                    && run.iter().all(|item| {
                        matches!(item, Element::LineBreak | Element::LineBreaks(_))
                    });
            if scored && !follows_anchor_break {
                let mut popped = false;
                while matches!(
                    run.last(),
                    Some(Element::LineBreak | Element::LineBreaks(_))
                ) {
                    run.pop();
                    popped = true;
                }
                if keep_preceding_break && popped {
                    run.push(Element::LineBreak);
                }
            }
            let current = *ordinal;
            *ordinal += 1;
            if valid.contains(&current) {
                if scored
                    && scored_after_anchor_break
                    && !effects.scored_span_closed
                    && matches!(output.last(), Some(Element::Anchor { .. }))
                    && !run.is_empty()
                    && run.iter().all(|item| {
                        matches!(item, Element::Text(text) if text.trim().is_empty())
                    })
                {
                    run.clear();
                }
                let closed_scored_anchor = active
                    .anchor_position()
                    .is_some_and(|position| active.scope_is_scored(position));
                if !wikidot_close_anchor_scope(
                    &mut output,
                    &mut run,
                    active,
                    &mut last_run_outer_scope,
                    true,
                ) {
                    flush_run(&mut output, &mut run, active, &mut last_run_outer_scope);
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
                    && !effects.scored_span_closed
                    && matches!(output.last(), Some(Element::Anchor { .. }))
                {
                    output.push(Element::LineBreak);
                }
                let leading_space =
                    matches!(source.peek(), Some(Element::Text(text)) if text == " ");
                if leading_space {
                    source.next();
                    let at_start = output.is_empty() && run.is_empty();
                    let empty_scored_anchor_body = scored
                        && matches!(
                            source.peek(),
                            Some(Element::Partial(PartialElement::InlineAnchorClose(_)))
                        );
                    if !empty_scored_anchor_body
                        && span_leading_space_hoists(at_start, active, &output)
                    {
                        run.push(text!(" "));
                        flush_run(
                            &mut output,
                            &mut run,
                            active,
                            &mut last_run_outer_scope,
                        );
                    }
                }
                active.push(
                    ScopeKind::Anchor,
                    ScopeWrapper::Anchor { attributes, target },
                    scored,
                );
                if let Some(scope) = active.scopes.last_mut() {
                    scope.keep_closing_break = keep_closing_break;
                    scope.keep_trailing_break = keep_trailing_break;
                }
                if scored {
                    if scored_after_list {
                        active.scored_anchor_after_list_position =
                            active.anchor_position();
                    }
                    effects.scored_span_opened_at_start |=
                        at_start && !opened_unscored_in_sequence;
                    effects.scored_anchor_opened_at_start |=
                        at_start && !opened_unscored_in_sequence;
                    *trim_next_break = true;
                } else {
                    opened_unscored_in_sequence = true;
                }
            } else {
                flush_run(&mut output, &mut run, active, &mut last_run_outer_scope);
            }
            continue;
        }
        if let Element::Partial(PartialElement::InlineAnchorClose(close_source)) = element
        {
            let resolved = active.peek_close(InlineTag::Anchor);
            // The heading barrier's post-closer tail: the heading block already
            // closed the open element on live, so this closer finds nothing to
            // close. It is consumed and the anchor stays on the inline stack,
            // reopening on later content (aw-anchor-close-on-heading:
            // <p><a></a></p> after the heading, then the post-list wrapper
            // inside the anchor). A scope the tail opened itself closes
            // normally (resolved position is at or above the watermark).
            if valid.contains(&*ordinal)
                && matches!(
                    active.wrap_suppression,
                    ScopeWrapSuppression::BeforeOrdinal(watermark)
                        if resolved.is_some_and(|position| position < watermark)
                )
            {
                *ordinal += 1;
                continue;
            }
            // B2 (item 82 residual): an anchor whose scope crossed an explicit
            // list and closes inside the frame after it pops the post-list
            // heading wrapper on live (the post-list content lands bare). Only
            // a close *before* the frame's own closer line counts; a close
            // after the literal is the crossing-anchor shape, which keeps the
            // wrapper (fix_crossing_anchor_breaks). Closes in a nested
            // sequence (a list item) never see a list in their own output.
            if valid.contains(&*ordinal) && !pending_block_closer_literal(&output, &run) {
                let crosses_list = match resolved {
                    Some(position) => {
                        active.scopes[position].origin
                            < active.list_crossing.last_list_ordinal
                    }
                    None => true,
                };
                if crosses_list {
                    active.list_crossing.post_list_crossed_close = true;
                }
            }
            let scored =
                resolved.is_some_and(|position| active.scope_is_scored(position));
            let keep_closing_break = resolved
                .is_some_and(|position| active.scopes[position].keep_closing_break);
            let keep_trailing_break = resolved
                .is_some_and(|position| active.scopes[position].keep_trailing_break);
            let outer_scored_inner_close = resolved.is_none()
                && valid.contains(ordinal)
                && active.nested_scored_inner_anchor_closers > 0;
            let outer_scored_anchor_close = resolved.is_none()
                && valid.contains(ordinal)
                && (active.nested_scored_anchor_closers > 0
                    || active.nested_scored_inner_anchor_closers > 0);
            let closed_at_start = output.is_empty() && run.is_empty();
            let empty = !resolved
                .is_some_and(|position| active.scope_has_content(position))
                && run.iter().all(|element| {
                    matches!(element, Element::Text(text) if text.trim().is_empty())
                });
            let trailing_space =
                !scored && matches!(run.last(), Some(Element::Text(text)) if text == " ");
            let trailing_break = !scored
                && !outer_scored_anchor_close
                && matches!(run.last(), Some(Element::LineBreak));
            let next_starts_with_space = matches!(
                source.peek(),
                Some(Element::Text(text)) if text.starts_with(' ')
            );
            if trailing_space && resolved.is_none() && valid.contains(ordinal) {
                run.pop();
            }
            if (scored && !keep_closing_break) || outer_scored_anchor_close {
                let mut popped_break = false;
                while matches!(
                    run.last(),
                    Some(Element::LineBreak | Element::LineBreaks(_))
                ) {
                    run.pop();
                    popped_break = true;
                }
                if popped_break && outer_scored_inner_close {
                    while let Some(Element::Text(text)) = run.last_mut() {
                        let trimmed = text.trim_end_matches([' ', '\t']);
                        if trimmed.is_empty() {
                            run.pop();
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
                run.pop();
            }
            flush_close_run(
                &mut output,
                &mut run,
                active,
                &mut last_run_outer_scope,
                &mut run_has_content,
            );
            let preserve_empty_owner_space = empty
                && !scored
                && matches!(source.peek(), Some(Element::Footnote(_)))
                && sequence_starts_with_repeated_list_marker(&output, &run)
                && sequence_ends_with_space(&output, &run);
            let hoisted_trailing_space =
                matches!(output.last(), Some(Element::Text(text)) if text == " ");
            let scope_materialized =
                resolved.is_some_and(|position| active.scope_has_content(position));
            let current = *ordinal;
            *ordinal += 1;
            if valid.contains(&current) {
                if !(preserve_empty_owner_space || empty && scored) && scope_materialized
                {
                    trim_trailing_space(&mut output);
                }
                if let Some(position) = resolved {
                    let crossed_collapsible_empty_close = active
                        .scope_is_pending(position)
                        && (after_collapsible
                            || matches!(
                                output.last(),
                                Some(Element::Collapsible { .. })
                            ));
                    let crossed_table_scored_empty_close =
                        scored && active.scope_is_pending(position) && after_table;
                    let crossed_blockquote_scored_empty_close = scored
                        && active.scope_is_pending(position)
                        && active.scope_has_content(position)
                        && after_blockquote;
                    if !crossed_collapsible_empty_close
                        && !crossed_table_scored_empty_close
                        && !crossed_blockquote_scored_empty_close
                        && (!active.scope_has_content(position)
                            || !active.scope_materialized(position))
                    {
                        run.push(Element::Partial(
                            PartialElement::WikidotEmptyInlineOwner,
                        ));
                        flush_run(
                            &mut output,
                            &mut run,
                            active,
                            &mut last_run_outer_scope,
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
                        if output.is_empty()
                            && run.is_empty()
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
                    && (!trailing_break || !saw_block || saw_table_block)
                {
                    if source.peek().is_some() {
                        output.push(text!(" "));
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
                        effects.scored_inner_anchor_closed = true;
                        effects.scored_inner_anchor_content_after = false;
                        effects.scored_span_closed_at_start |= closed_at_start;
                        *trim_next_break = true;
                    }
                } else if resolved.is_none()
                    && active.istack_unlinked_unscored_anchor_closers > 0
                {
                    active.istack_unlinked_unscored_anchor_closers -= 1;
                } else if resolved.is_none() && active.nested_unscored_anchor_closers > 0
                {
                    active.nested_unscored_anchor_closers -= 1;
                }
                if scored || outer_scored_block_close {
                    effects.scored_span_closed = true;
                    effects.scored_span_closed_anywhere = true;
                    effects.scored_span_closed_at_start |= closed_at_start;
                    effects.scored_span_content_after = false;
                    if !keep_trailing_break {
                        *trim_next_break = true;
                    }
                }
                preserve_space_before_footnote |= preserve_empty_owner_space;
            } else {
                if !close_source.trim().is_empty() {
                    run_has_content = true;
                }
                run.push(Element::Text(close_source));
            }
            continue;
        }
        if let Element::Partial(PartialElement::InlineFormatOpen(kind)) = element {
            flush_run(&mut output, &mut run, active, &mut last_run_outer_scope);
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
                run.push(Element::Text(Cow::Borrowed(kind.open_marker())));
                run_has_content = true;
            }
            continue;
        }
        if let Element::Partial(PartialElement::InlineFormatClose(kind)) = element {
            let current = *ordinal;
            *ordinal += 1;
            if valid.contains(&current) {
                let had_trailing_break = matches!(run.last(), Some(Element::LineBreak));
                close_flattened_scope(
                    &mut output,
                    &mut run,
                    active,
                    &mut last_run_outer_scope,
                    &mut run_has_content,
                    FlattenedScopeClose {
                        tag: inline_tag_for_ctype(kind.container_type()),
                        close_kind: ScopeKind::Format(kind),
                        close_ordinal: current,
                        next: source.peek(),
                    },
                );
                if had_trailing_break
                    && matches!(run.last(), Some(Element::LineBreak))
                    && matches!(source.peek(), Some(Element::Text(text)) if text.starts_with(' '))
                    && let Some(Element::Text(text)) = source.next()
                {
                    let trimmed = text.trim_start_matches(' ');
                    if !trimmed.is_empty() {
                        run.push(Element::Text(Cow::Owned(trimmed.to_owned())));
                        run_has_content = true;
                    }
                }
            } else {
                run.push(Element::Text(Cow::Borrowed(kind.close_marker())));
                run_has_content = true;
            }
            continue;
        }
        if let Element::Partial(PartialElement::InlineColorOpen(color, background)) =
            element
        {
            flush_run(&mut output, &mut run, active, &mut last_run_outer_scope);
            let current = *ordinal;
            *ordinal += 1;
            if valid.contains(&current) {
                active.push(
                    ScopeKind::Color,
                    ScopeWrapper::Color { color, background },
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
                    &mut output,
                    &mut run,
                    active,
                    &mut last_run_outer_scope,
                    &mut run_has_content,
                    FlattenedScopeClose {
                        tag: InlineTag::Span,
                        close_kind: ScopeKind::Color,
                        close_ordinal: current,
                        next: source.peek(),
                    },
                );
            } else {
                run.push(text!("##"));
                run_has_content = true;
            }
            continue;
        }
        if let Element::BibliographyBlock { index, .. } = &element
            && let Some(context) = bib.as_mut()
            && !context.lowered.get(*index).copied().unwrap_or(true)
        {
            flush_run(&mut output, &mut run, active, &mut last_run_outer_scope);
            if active.has_anchor_scope() {
                close_live_anchor(
                    &mut output,
                    &mut run,
                    active,
                    &mut last_run_outer_scope,
                );
                let ghosts = active.nested_empty_copies();
                if let Some(bibliography) =
                    context.bibliographies.slice_mut().get_mut(*index)
                {
                    bibliography.set_wikidot_block_open_elements(ghosts);
                }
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
            output.push(element);
            last_run_outer_scope.reset();
            continue;
        }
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
                            &mut output,
                            &mut run,
                            active,
                            &mut last_run_outer_scope,
                        );
                        active.push_with_origin(
                            scope_kind_of_wrapper(wrapper),
                            wrapper.clone(),
                            false,
                            *ordinal,
                        );
                        let children = match &mut element {
                            Element::Container(data) => {
                                std::mem::take(data.elements_mut())
                            }
                            Element::Color { elements, .. } => std::mem::take(elements),
                            _ => Vec::new(),
                        };
                        run.extend(children);
                        run_has_content = true;
                        flush_run(
                            &mut output,
                            &mut run,
                            active,
                            &mut last_run_outer_scope,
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
                            active.push_with_origin(
                                kind,
                                leftover_wrapper,
                                scored,
                                origin,
                            );
                        }
                        continue;
                    }
                }
                if nested_active.preserved_trailing_space_in_inline {
                    mark_preserve_trailing_space(&mut element);
                }
                run.push(element);
                run_has_content = true;
                if nested_active.hoisted_trailing_space_out {
                    if source.peek().is_some() {
                        run.push(text!(" "));
                        preserve_space_before_footnote |=
                            matches!(source.peek(), Some(Element::Footnote(_)));
                    } else if active.hoist_trailing_space_at_end {
                        active.hoisted_trailing_space_out = true;
                    }
                }
                stopped_anchor_commit = stopped_carries_anchor_close;
            } else {
                flush_run(&mut output, &mut run, active, &mut last_run_outer_scope);
                output.push(element);
                last_run_outer_scope.reset();
            }
        } else if !matches!(element, Element::Partial(_))
            && element.paragraph_safe()
            && !contains_inline_scope_control(&element)
            && !format_label_inside_segment(&element)
        {
            if stopped_anchor_commit
                && matches!(element, Element::LineBreak | Element::LineBreaks(_))
            {
                stopped_anchor_commit = false;
                flush_run(&mut output, &mut run, active, &mut last_run_outer_scope);
                if let Some(position) = active.anchor_position() {
                    active.commit_close_no_reopen(position);
                    active.pop_istack_through_anchor();
                }
                output.push(element);
                last_run_outer_scope.reset();
                continue;
            }
            if matches!(element, Element::LineBreak | Element::LineBreaks(_))
                && matches!(run.last(), Some(Element::Text(text)) if text == " ")
            {
                run.pop();
            }
            if inline_scope_parts(&element).is_some() {
                active.apply_subtree_istack(&mut element);
            }
            if active.has_anchor_scope() && wikidot_inline_closes_anchor(&element) {
                let closed_scored_anchor = active
                    .anchor_position()
                    .is_some_and(|position| active.scope_is_scored(position));
                let closed = wikidot_close_anchor_scope(
                    &mut output,
                    &mut run,
                    active,
                    &mut last_run_outer_scope,
                    false,
                );
                if closed && closed_scored_anchor {
                    active.nested_scored_anchor_closers += 1;
                }
                if closed && let Element::Footnote(reference) = &mut element {
                    reference.broke_anchor = true;
                }
            }
            run.push(element);
            run_has_content = true;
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
            if matches!(element, Element::Table(_)) {
                saw_table_block = true;
            }
            saw_block = true;
            let list_legacy = matches!(element, Element::List { .. });
            // Tail markers stay on non-stopped lists for the rewrite pass
            // (fr73 consumes crossed-pair tails lowering never sees; the
            // rewrite strips leftovers, so none reaches the tree). Stopped
            // lists are cleaned here with the stops marker.
            let mut blank_anchor_reopen = false;
            let mut vanished_empty_explicit_list = false;
            let stopped_pair_ends_at_list = if list_legacy {
                if let Element::List { attributes, .. } = &mut element {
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
                }
            } else {
                false
            };
            let mut child_hoisted_trailing_space = false;
            if list_legacy {
                let native_list_takes_run_breaks = matches!(
                    element,
                    Element::List {
                        wikidot_explicit_block: false,
                        ..
                    }
                ) && active.has_span_or_size_scope()
                    && !matches!(
                        run.last(),
                        Some(Element::LineBreak | Element::LineBreaks(_))
                    )
                    && run.iter().any(|run_element| match run_element {
                        Element::LineBreak | Element::LineBreaks(_) => false,
                        Element::Text(text) => !text.trim().is_empty(),
                        _ => true,
                    });
                if native_list_takes_run_breaks {
                    run.push(Element::LineBreak);
                    run.push(Element::LineBreak);
                }
                flush_run(&mut output, &mut run, active, &mut last_run_outer_scope);
                if matches!(
                    element,
                    Element::List {
                        wikidot_explicit_block: true,
                        ..
                    }
                ) {
                    end_anchor_at_explicit_list(
                        &mut output,
                        &mut run,
                        active,
                        &mut last_run_outer_scope,
                        blank_anchor_reopen,
                    );
                }
                let synthetic_non_empty_before: Vec<bool> =
                    match &element {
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
                                } => !elements.is_empty()
                                    && attributes.get().get("style").is_some_and(|s| {
                                        s == "list-style: none"
                                            || s == "list-style: none; display: inline"
                                    }),
                                _ => false,
                            })
                            .collect(),
                        _ => Vec::new(),
                    };
                lower_children(
                    &mut element,
                    valid,
                    ordinal,
                    active,
                    trim_next_break,
                    segment,
                    bib,
                );
                if !synthetic_non_empty_before.is_empty()
                    && let Element::List { items, .. } = &mut element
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
                    // A stopped pair whose body is only breaks + the list ends
                    // at the list: live retires the enclosing span/size scopes
                    // there (and drops any anchor), so only the item reopen
                    // carries them; later content is unstyled.
                    active.retire_span_scopes();
                    active.retire_size_scopes();
                    active.drop_anchor_scopes();
                }
            } else {
                if active.in_blockquote_children
                    && let Element::Container(mut container) = element
                {
                    let unwrap_scored_anchor_open = container.ctype()
                        == ContainerType::Paragraph
                        && source.peek().is_none()
                        && matches!(
                            container.elements().last(),
                            Some(Element::Partial(PartialElement::InlineAnchorOpen(attrs, _)))
                                if attrs.get().contains_key(WIKIDOT_SCORE_ANCHOR_ATTRIBUTE)
                        );
                    let unwrap_scored_close = unwrap_scored_anchor_open
                        || (container.ctype() == ContainerType::Paragraph
                            && match paragraph_ends_with_unmatched_close(
                                container.elements(),
                            ) {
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
                            &mut output,
                            &mut run,
                            active,
                            &mut last_run_outer_scope,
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
                                after_blockquote: false,
                            },
                        );
                        active.in_blockquote_children = prev_bq;
                        output.append(container.elements_mut());
                        continue;
                    }
                    element = Element::Container(container);
                }
                let block_boundary = is_block_boundary(&element);
                // 62(b) defect 2 (align-div-in-item): a break-only scope segment
                // at a paragraph/block→block boundary is owned by block assembly.
                // Live swallows it; crossed-scope lowering otherwise emits it as
                // a bare `<span><br>…</span>`. Drop a discrete break-only span
                // element, or a break-only run, when bracketed by a paragraph or
                // block-boundary output and a block-boundary (sibling/next).
                let last_is_pb = matches!(
                    output.last(),
                    Some(Element::Container(c)) if c.ctype() == ContainerType::Paragraph
                ) || output.last().is_some_and(is_block_boundary);
                let next_is_block_boundary_not_align = matches!(
                    source.peek(),
                    Some(next) if is_block_boundary(next)
                        && !matches!(next, Element::Container(c) if matches!(c.ctype(), ContainerType::Align(_)))
                );
                if block_boundary
                    && !matches!(&element, Element::Container(c) if matches!(c.ctype(), ContainerType::Align(_)))
                    && !run.is_empty()
                    && last_is_pb
                    && active.has_active_scope()
                    && run
                        .iter()
                        .all(|e| matches!(e, Element::LineBreak | Element::LineBreaks(_)))
                {
                    run.clear();
                }
                if is_break_only_span(&element)
                    && last_is_pb
                    && next_is_block_boundary_not_align
                    && active.has_active_scope()
                {
                    continue;
                }
                if block_boundary && active.has_active_scope() {
                    strip_trailing_space_from_vec(&mut run);
                }
                if is_wikidot_heading(&element) {
                    emit_heading_inline_closure(
                        &mut output,
                        &mut run,
                        active,
                        &mut last_run_outer_scope,
                    );
                }
                flush_run(&mut output, &mut run, active, &mut last_run_outer_scope);
                if matches!(element, Element::TabView(_)) {
                    emit_tabview_lead_segment(&mut output, active);
                }
                if !bare_root
                    && matches!(
                        &element,
                        Element::Container(c)
                            if matches!(c.ctype(), ContainerType::Align(_))
                    )
                    && output.last().is_some_and(is_break_only_span)
                    && let Some(id_spans) = active_id_span_wrappers(active)
                {
                    output.push(Element::Container(Container::new(
                        ContainerType::Paragraph,
                        wrap_scope_elements(&id_spans, Vec::new()),
                        AttributeMap::new(),
                    )));
                }
                let is_paragraph = matches!(
                    &element,
                    Element::Container(container)
                        if container.ctype() == ContainerType::Paragraph
                );
                let mut skip_lower_children = false;
                if block_boundary {
                    if !segment {
                        active.drop_anchor_scopes();
                    } else if !matches!(element, Element::Table(_)) {
                        if align_head_joins_previous_chunk(&output, &element, active)
                            && let Some(position) = active.anchor_position()
                        {
                            active.kill_from(position);
                        }
                        close_live_anchor(
                            &mut output,
                            &mut run,
                            active,
                            &mut last_run_outer_scope,
                        );
                        active.enter_block();
                        if matches!(
                            &element,
                            Element::Container(c)
                                if matches!(c.ctype(), ContainerType::Align(_))
                        ) {
                            active.sync_chain_to_istack();
                        }
                        if let Element::Collapsible {
                            wikidot_block_open_elements,
                            ..
                        } = &mut element
                            && active.has_anchor_scope()
                        {
                            *wikidot_block_open_elements = active.nested_empty_copies();
                            if let Some(position) = active.anchor_position() {
                                active.kill_from(position);
                            }
                        }
                        if let Element::Code(code_block) = &mut element
                            && active.has_anchor_scope()
                        {
                            code_block.wikidot_block_open_elements =
                                active.nested_empty_copies();
                            if let Some(position) = active.anchor_position() {
                                active.kill_from(position);
                            }
                        }
                        if let Element::Math {
                            wikidot_block_open_elements,
                            ..
                        } = &mut element
                            && active.has_anchor_scope()
                        {
                            *wikidot_block_open_elements = active.nested_empty_copies();
                            if let Some(position) = active.anchor_position() {
                                active.kill_from(position);
                            }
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
                        } else if matches!(
                            element,
                            Element::Module(_) | Element::Style(_)
                        ) {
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
                        output.extend(active.nested_empty_copies());
                        active.pop_istack_through_anchor();
                        active.kill_from(position);
                        if has_scored_anchor {
                            active.nested_scored_inner_anchor_closers += 1;
                        }
                    }
                } else if is_paragraph && segment {
                    if !matches!(output.last(), Some(Element::Table(_))) {
                        active.sync_chain_to_istack();
                    }
                    if active.in_blockquote_children
                        && matches!(
                            output.last(),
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
                        output.append(&mut active.copies_from(position));
                        active.kill_from(position);
                        active.killed_scored_anchor_closers += 1;
                    }
                    close_live_anchor(
                        &mut output,
                        &mut run,
                        active,
                        &mut last_run_outer_scope,
                    );
                    if active.heading.wrapper_dying {
                        active.heading.wrapper_dying = false;
                        if let Some(wrapper) = active.heading.wrapper.take() {
                            active.kill_scope(wrapper);
                        }
                    }
                    active.pend_all();
                }
                if let Element::WikidotBlockFrame {
                    collapsible_link: Some(link),
                    ..
                } = &mut element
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
                attach_wikidot_block_label_spans(
                    &mut element,
                    active,
                    &mut *trim_next_break,
                );
                let watermark = if block_boundary {
                    Some(active.begin_watch())
                } else {
                    None
                };
                let is_reopen_collapsible = is_wikidot_reopen_collapsible_frame(&element);
                if is_reopen_collapsible {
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
                    pushed_inline =
                        !active.istack.iter().any(|entry| entry.tag() == *tag);
                    active.istack_push_inline(*tag, wrapper.clone());
                }
                let prev_hoist_at_end = active.hoist_trailing_space_at_end;
                let prev_hoisted_out = active.hoisted_trailing_space_out;
                let prev_preserved_trailing_space =
                    active.preserved_trailing_space_in_inline;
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
                    c.elements_mut().push(Element::Container(Container::new(
                        ContainerType::Paragraph,
                        wrap_scope_elements(&id_spans, Vec::new()),
                        AttributeMap::new(),
                    )));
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
                        anchor_elems.push(Element::LineBreaks(
                            std::num::NonZeroU32::new(2).unwrap(),
                        ));
                        let len = elems.len();
                        if len >= 3
                            && matches!(
                                &elems[len - 3],
                                Element::Container(prev)
                                    if matches!(prev.ctype(), ContainerType::Align(_))
                            )
                            && matches!(elems[len - 2], Element::LineBreak)
                        {
                            elems[len - 2] = Element::LineBreaks(
                                std::num::NonZeroU32::new(2).unwrap(),
                            );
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
                if let Element::Collapsible {
                    show_bottom: true,
                    wikidot_label_spans,
                    wikidot_bottom_label_spans,
                    ..
                } = &mut element
                {
                    let after_spans = active.wikidot_collapsible_label_spans();
                    if after_spans != *wikidot_label_spans {
                        *wikidot_bottom_label_spans = Some(after_spans);
                    }
                }
                active.heading.next_is_reopen_collapsible = previous_next_reopen;
                // 62(b) defect 2, B-open-P (adi4-note-then-align): when an
                // align follows a block+preserved-break sibling, live drops the
                // align body's leading break-only scope segment.
                if matches!(&element, Element::Container(c) if matches!(c.ctype(), ContainerType::Align(_)))
                    && matches!(
                        output.as_slice(),
                        [.., boundary, last]
                            if is_break_only_span(last) && is_block_boundary(boundary)
                    )
                    && let Element::Container(c) = &mut element
                {
                    while matches!(c.elements().first(), Some(e) if is_break_only_span(e))
                    {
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
                    output.push(Element::Container(Container::new(
                        ContainerType::Paragraph,
                        wrapped,
                        AttributeMap::new(),
                    )));
                    last_run_outer_scope.reset();
                } else if active_after == 0 {
                    output.extend(wrap_scope_elements(&scopes, vec![Element::LineBreak]));
                    last_run_outer_scope.reset();
                }
            }
            let is_tabview = matches!(element, Element::TabView(_));
            let is_vanished_empty_list =
                matches!(&element, Element::List { items, .. } if items.is_empty());
            if !vanished_empty_explicit_list
                && !is_empty_paragraph(&element)
                && !is_vanished_empty_div(&element)
                && !is_vanished_empty_list
            {
                output.push(element);
                last_run_outer_scope.reset();
                if child_hoisted_trailing_space {
                    if source.peek().is_some() {
                        run.push(text!(" "));
                        run_has_content = true;
                        preserve_space_before_footnote |=
                            matches!(source.peek(), Some(Element::Footnote(_)));
                    } else if active.hoist_trailing_space_at_end {
                        active.hoisted_trailing_space_out = true;
                    }
                }
            } else if vanished_empty_explicit_list || is_vanished_empty_div(&element) {
                // A dropped empty div still segments the enclosing span:
                // live splits the span at the vanished div (spannext b).
                // The segment=true path gets the same effect by promoting
                // the div with an owner; the footnote (segment=false) path
                // would otherwise merge the segments across it.
                last_run_outer_scope.reset();
            }
            if is_tabview {
                emit_tabview_trail_segment(&mut output, source.peek(), active);
            }
        } else if matches!(element, Element::Iframe { .. }) && active.has_active_scope() {
            // Element::paragraph_safe() is false, so the leaf arm would emit
            // the iframe beside the open scope. The legacy parse flag already
            // kept it in the paragraph. The closer would then see an empty
            // scope and drop the span, or emit the anchor after the iframe.
            run.push(element);
            run_has_content = true;
        } else if html_joins_open_inline_scope(&element, active) {
            let artifact = wikidot_html_structural_scope_artifact(active);
            if html_line_boundary
                && artifact.is_some()
                && matches!(run.last(), Some(Element::LineBreak))
            {
                run.pop();
            }
            run.push(element);
            if let Some(artifact) = artifact {
                run.push(Element::Text(Cow::Owned(artifact)));
            }
            run_has_content = true;
        } else {
            if html_line_boundary
                && matches!(
                    &element,
                    Element::Html { contents, .. } if !contents.contains("[[/")
                )
                && matches!(run.last(), Some(Element::LineBreak))
            {
                run.pop();
            }
            flush_run(&mut output, &mut run, active, &mut last_run_outer_scope);
            saw_block = true;
            if let Element::ClearFloat(clear_float) = element
                && active
                    .anchor_position()
                    .is_some_and(|position| !active.scope_is_scored(position))
            {
                let mut attrs = AttributeMap::new();
                attrs.insert("style", Cow::Borrowed(clear_float.wd_html_style()));
                output.push(Element::Container(Container::new(
                    ContainerType::Div,
                    active.nested_empty_copies(),
                    attrs,
                )));
            } else if !is_vanished_empty_div(&element) {
                output.push(element);
            }
            last_run_outer_scope.reset();
        }
    }
    effects.scored_span_at_end =
        effects.scored_span_closed_anywhere && !effects.scored_span_content_after;
    effects.scored_inner_anchor_join_at_end =
        effects.scored_inner_anchor_closed && !effects.scored_inner_anchor_content_after;
    flush_run(&mut output, &mut run, active, &mut last_run_outer_scope);
    active.kill_definition_term_nested_span_scopes();
    if segment && active.any_live_unmaterialized() {
        emit_segment_copies(&mut output, &mut run, active, &mut last_run_outer_scope);
    }
    *elements = output;
    effects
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
                after_blockquote: false,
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
        Element::Color {
            color, background, ..
        } => Some((
            InlineTag::Span,
            ScopeWrapper::Color {
                color: color.clone(),
                background: *background,
            },
        )),
        Element::Raw(_) | Element::AngleRaw(_) => Some((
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
        Element::Color { elements, .. } => Some(elements),
        _ => None,
    }
}

fn subtree_children_mut<'a, 't>(
    element: &'a mut Element<'t>,
) -> Option<&'a mut [Element<'t>]> {
    match element {
        Element::Container(container) => Some(container.elements_mut()),
        Element::Color { elements, .. } => Some(elements),
        _ => None,
    }
}

fn wrap_scope_elements<'t>(
    scopes: &[(ContainerType, AttributeMap<'t>)],
    mut elements: Vec<Element<'t>>,
) -> Vec<Element<'t>> {
    for (ctype, attributes) in scopes {
        elements = vec![Element::Container(Container::new(
            *ctype,
            elements,
            attributes.clone(),
        ))];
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
        (
            Element::Color {
                color: x_color,
                background: x_background,
                ..
            },
            Element::Color {
                color: y_color,
                background: y_background,
                ..
            },
        ) => x_color == y_color && x_background == y_background,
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
        Element::Color { elements, .. } => elements,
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
            previous.elements_mut().extend(Vec::from(next));
            true
        }
        (
            Element::Color {
                color: previous_color,
                background: previous_background,
                elements: previous_elements,
                attributes: previous_attributes,
            },
            Element::Color {
                color: next_color,
                background: next_background,
                elements: next_elements,
                attributes: next_attributes,
            },
        ) if previous_color == &next_color
            && previous_background == &next_background
            && previous_attributes == &next_attributes =>
        {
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
            previous_elements.extend(next_elements);
            true
        }
        _ => false,
    }
}

fn elements_render_empty(elements: &[Element<'_>]) -> bool {
    elements.iter().all(|element| {
        matches!(
            element,
            Element::Partial(PartialElement::WikidotEmptyInlineOwner)
        )
    })
}

fn scope_wrapper_is_empty(element: &Element<'_>) -> bool {
    match element {
        Element::Container(container) => elements_render_empty(container.elements()),
        Element::Color { elements, .. } => elements_render_empty(elements),
        Element::Anchor { elements, .. } => elements_render_empty(elements),
        _ => false,
    }
}

fn empty_inline_scope_vanishes(element: &Element<'_>) -> bool {
    match element {
        Element::Container(container) => {
            is_inline_scope_ctype(container.ctype())
                && elements_render_empty(container.elements())
                && !(container.ctype() == ContainerType::Span
                    && (container.attributes().get().contains_key("id")
                        || container
                            .attributes()
                            .get()
                            .contains_key(WIKIDOT_RETAIN_EMPTY_SPAN_MARKER)))
                && !container
                    .attributes()
                    .get()
                    .contains_key("data-ftml-retain-control-format")
        }
        Element::Color { elements, .. } => elements_render_empty(elements),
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
    attributes.contains_key(WIKIDOT_RETAIN_EMPTY_SPAN_MARKER)
        && attributes
            .keys()
            .any(|key| key.as_ref() == "class" || key.as_ref() == "style")
        && attributes.keys().all(|key| {
            matches!(key.as_ref(), "class" | "style")
                || key.as_ref() == WIKIDOT_RETAIN_EMPTY_SPAN_MARKER
        })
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
        let replacement = Element::Container(Container::new(
            ContainerType::Paragraph,
            vec![Element::LineBreak],
            AttributeMap::new(),
        ));
        elements.splice(shell_index..end, [replacement]);
        index = shell_index + 1;
    }
}

fn drop_empty_inline_scopes(elements: &mut Vec<Element>) {
    hoist_closed_container_leading_spaces(elements);
    for element in elements.iter_mut() {
        visit_children_mut(element, &mut |children| drop_empty_inline_scopes(children));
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
    hoist_closed_container_leading_spaces(elements);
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

fn hoist_closed_container_leading_spaces(elements: &mut Vec<Element>) {
    let mut index = 0;
    while index < elements.len() {
        let hoist = matches!(
            &elements[index],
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
                ) && container.elements().first().is_some_and(is_separator_run)
        );
        if hoist {
            let Element::Container(container) = &mut elements[index] else {
                unreachable!("hoist check requires a container");
            };
            container.elements_mut().remove(0);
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
        Element::Color { elements, .. } | Element::Anchor { elements, .. } => {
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
            Element::Color { elements, .. } if elements_render_empty(elements)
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
            items.retain(|item| !vanished_list_item(item));
            strip_control_only_list_item_markers(items);
        }
    }
    elements.retain(|element| !vanished_block(element));
    for element in elements.iter_mut() {
        if let Element::Container(container) = element {
            container
                .attributes_mut()
                .remove(WIKIDOT_CONTROL_ONLY_PARAGRAPH_MARKER);
            container
                .attributes_mut()
                .remove(WIKIDOT_RETAIN_EMPTY_SPAN_MARKER);
            container
                .attributes_mut()
                .remove(WIKIDOT_PRESERVE_TRAILING_SPACE_MARKER);
            container
                .attributes_mut()
                .remove("data-ftml-retain-control-format");
        } else if let Element::Color { attributes, .. } = element {
            attributes.remove(WIKIDOT_PRESERVE_TRAILING_SPACE_MARKER);
        }
    }
}

fn strip_control_only_list_item_markers(items: &mut [ListItem<'_>]) {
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
            wikidot_unclosed,
            ..
        } => items.is_empty() && !wikidot_unclosed,
        _ => false,
    }
}

fn vanished_list_item(item: &ListItem) -> bool {
    match item {
        ListItem::Elements {
            attributes,
            elements,
        } => {
            attributes.get().is_empty()
                && !attributes
                    .get()
                    .contains_key(crate::tree::WIKIDOT_CONTROL_ONLY_LIST_ITEM_MARKER)
                && all_whitespace_text(elements)
        }
        ListItem::SubList { .. } => false,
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
        Element::WikidotBlockFrame {
            attributes,
            children,
            collapsible_link: None,
            ..
        } if attributes.get().is_empty() && children.is_empty()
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
        return;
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
        Element::Color { attributes, .. } => {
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
        Element::Color {
            elements,
            attributes,
            ..
        } => {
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
        Element::Image {
            alignment: Some(_),
            ..
        }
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
    let Element::Image {
        source,
        link,
        alignment: Some(align),
        attributes,
        target,
    } = element
    else {
        return element;
    };
    let mut div_attributes = AttributeMap::new();
    div_attributes.insert("class", align.wikidot_image_container_class());
    let inner = Element::Image {
        source,
        link,
        alignment: None,
        attributes,
        target,
    };
    Element::Container(Container::new(
        ContainerType::Div,
        vec![inner],
        div_attributes,
    ))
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

struct FlattenedScopeClose<'a, 't> {
    tag: InlineTag,
    close_kind: ScopeKind,
    close_ordinal: usize,
    next: Option<&'a Element<'t>>,
}

fn close_flattened_scope<'t>(
    output: &mut Vec<Element<'t>>,
    run: &mut Vec<Element<'t>>,
    active: &mut ActiveScopes<'t>,
    last_run_outer_scope: &mut RunMergeState,
    run_has_content: &mut bool,
    close: FlattenedScopeClose<'_, 't>,
) {
    let FlattenedScopeClose {
        tag,
        close_kind,
        close_ordinal,
        next,
    } = close;
    let next_starts_with_space =
        matches!(next, Some(Element::Text(text)) if text.starts_with(' '));
    let has_next = next.is_some();
    let resolved = active.resolve_close(close_ordinal, tag);
    if resolved.is_some_and(|position| active.has_anchor_above(position)) {
        active.pop_istack_through_anchor();
        return;
    }
    let empty = !resolved.is_some_and(|position| active.scope_has_content(position))
        && run.is_empty();
    let trailing_space = matches!(run.last(), Some(Element::Text(text)) if text == " ");
    let trailing_break = matches!(run.last(), Some(Element::LineBreak));
    let next_is_break = matches!(next, Some(Element::LineBreak | Element::LineBreaks(_)));
    if trailing_space {
        run.pop();
    }
    flush_close_run(output, run, active, last_run_outer_scope, run_has_content);
    let hoisted_trailing_space =
        matches!(output.last(), Some(Element::Text(text)) if text == " ");
    let crossed = resolved.is_some_and(|position| {
        active.active_tail != Some(position) || active.scopes[position].kind != close_kind
    });
    let keep_trailing_space = crossed
        && !next_starts_with_space
        && output.last().is_some_and(element_has_real_content);
    if !keep_trailing_space {
        trim_trailing_space(output);
    }
    if resolved.is_some() {
        active.tidy_close(tag);
    }
    let space_moves_out =
        trailing_space || hoisted_trailing_space || trailing_break && !next_is_break;
    if space_moves_out && !next_starts_with_space && !empty && has_next {
        run.push(text!(" "));
        *run_has_content = true;
    }
}

fn emit_segment_copies<'t>(
    output: &mut Vec<Element<'t>>,
    run: &mut Vec<Element<'t>>,
    active: &mut ActiveScopes<'t>,
    last_run_outer_scope: &mut RunMergeState,
) {
    if active.any_unmaterialized() {
        run.push(Element::Partial(PartialElement::WikidotEmptyInlineOwner));
        flush_run(output, run, active, last_run_outer_scope);
    }
}

fn wikidot_inline_closes_anchor(element: &Element<'_>) -> bool {
    match element {
        Element::Link { .. }
        | Element::AnchorName(_)
        | Element::Footnote(_)
        | Element::EquationReference(_)
        | Element::StandaloneButton(_)
        | Element::FileLink { .. }
        | Element::BibliographyCite { .. } => true,
        Element::Image { link, .. } => link.is_some(),
        _ => false,
    }
}

fn subtree_contains_anchor_producer(element: &Element<'_>) -> bool {
    if wikidot_inline_closes_anchor(element) {
        return true;
    }
    let mut found = false;
    visit_children(element, &mut |children| {
        found |= children.iter().any(subtree_contains_anchor_producer);
    });
    found
}

fn subtree_contains_anchor_close_partial(element: &Element<'_>) -> bool {
    if matches!(
        element,
        Element::Partial(PartialElement::InlineAnchorClose(_))
    ) {
        return true;
    }
    let mut found = false;
    visit_children(element, &mut |children| {
        found |= children.iter().any(subtree_contains_anchor_close_partial);
    });
    found
}

fn subtree_contains_anchor_open(element: &Element<'_>) -> bool {
    if matches!(
        element,
        Element::Partial(PartialElement::InlineAnchorOpen(..))
    ) {
        return true;
    }
    let mut found = false;
    visit_children(element, &mut |children| {
        found |= children.iter().any(subtree_contains_anchor_open);
    });
    found
}

fn element_is_whitespace_only(element: &Element<'_>) -> bool {
    match element {
        Element::Text(text) => text.trim().is_empty(),
        Element::Container(container) => {
            container.elements().iter().all(element_is_whitespace_only)
        }
        Element::Color { elements, .. } => {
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

fn wikidot_close_anchor_scope<'t>(
    output: &mut Vec<Element<'t>>,
    run: &mut Vec<Element<'t>>,
    active: &mut ActiveScopes<'t>,
    last_run_outer_scope: &mut RunMergeState,
    hoist_flushed_break: bool,
) -> bool {
    let Some(position) = active.anchor_position() else {
        return false;
    };
    // libtidy moves a closing element's trailing whitespace out to the next
    // text, so live leaves one separating space between the two closed copies
    // (saved pages muse-probe-fu82b-li-cross-anchor-two-anchors and
    // muse-probe-awb2-li-cross-anchor-two-anchors-text:
    // `<a><br></a> <a><br><br></a>`); a same-line pair keeps none
    // (muse-probe-awb2-li-cross-anchor-two-anchors-same-line).
    let flushed_copy_break = hoist_flushed_break
        && run.is_empty()
        && output.last().is_some_and(|last| {
            matches!(
                last,
                Element::Anchor { elements, .. }
                    if matches!(
                        elements.last(),
                        Some(Element::LineBreak | Element::LineBreaks(_))
                    )
            )
        });
    let trailing_break =
        matches!(run.last(), Some(Element::LineBreak)) || flushed_copy_break;
    let trailing_space = trim_run_trailing_space(run) || trailing_break;
    let empty = (!active.scope_has_content(position)
        || !active.scope_materialized(position))
        && run.iter().all(element_is_whitespace_only);
    if empty {
        // Retract the anchor stack entry BEFORE the scope kill (spcont
        // #1335 rule): `kill_from` drops the killed anchor's own istack
        // entry, so a pop afterwards drains every enclosing scope opened
        // outside the anchor. The empty wrapper flushes through the active
        // scopes so an enclosing span/size wraps it (spadj cell 2: live
        // `<span><a></a>...`, and the span must survive for the list).
        active.pop_istack_through_anchor();
        run.push(Element::Partial(PartialElement::WikidotEmptyInlineOwner));
        flush_run(output, run, active, last_run_outer_scope);
        active.kill_from(position);
        return true;
    }
    if run.iter().all(element_is_whitespace_only)
        && let ScopeWrapper::Anchor { attributes, target } =
            active.scope_wrapper(position)
        && let Some(Element::Anchor {
            target: flushed_target,
            attributes: flushed_attributes,
            elements,
        }) = output.last_mut()
        && *flushed_target == *target
        && *flushed_attributes == *attributes
        && elements.iter().all(element_is_whitespace_only)
    {
        *elements = vec![Element::Partial(PartialElement::WikidotEmptyInlineOwner)];
        active.pop_istack_through_anchor();
        active.kill_from(position);
        last_run_outer_scope.reset();
        return true;
    }
    flush_run(output, run, active, last_run_outer_scope);
    active.pop_istack_through_anchor();
    active.kill_from(position);
    if trailing_space {
        output.push(text!(" "));
    }
    true
}

fn end_anchor_at_explicit_list<'t>(
    output: &mut Vec<Element<'t>>,
    run: &mut Vec<Element<'t>>,
    active: &mut ActiveScopes<'t>,
    last_run_outer_scope: &mut RunMergeState,
    blank_anchor_reopen: bool,
) {
    let Some(position) = active.anchor_position() else {
        return;
    };
    if active.scope_is_pending(position) && active.scopes[position].lifecycle.afterlife {
        return;
    }
    if !active.scope_is_pending(position) {
        close_live_anchor(output, run, active, last_run_outer_scope);
    } else if blank_anchor_reopen && !active.scope_materialized(position) {
        // A blank quoted line closes the anchor in place and reopens it: live
        // repeats the empty anchor paragraph before the explicit list.
        let wrapper = active.scope_wrapper(position).clone();
        let owner = wrapper.wrap(vec![Element::Partial(
            PartialElement::WikidotEmptyInlineOwner,
        )]);
        output.push(Element::Container(Container::new(
            ContainerType::Paragraph,
            vec![owner],
            AttributeMap::new(),
        )));
    }
    let Some(position) = active.anchor_position() else {
        return;
    };
    // Retract the anchor stack entries BEFORE the scope kill: `kill_from`
    // drops the killed anchor own istack entry, so a pop-through-anchor
    // afterwards finds no Anchor to stop at and drains the entries of every
    // enclosing scope (span/size) opened outside the anchor - live keeps
    // those open across the list.
    active.pop_istack_through_anchor();
    active.kill_from(position);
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
        if let Some(last) = output.last_mut() {
            top_up_closed_copy_breaks(last, 2);
        }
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
    children.push(Element::Container(Container::new(
        ContainerType::Paragraph,
        copy,
        AttributeMap::new(),
    )));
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
        Element::Color { elements, .. } | Element::Anchor { elements, .. } => {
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
        Element::Module(Module::Runtime { name, .. })
            if !Module::is_wikidot_standard_runtime_name(name) =>
        {
            Some(name.clone())
        }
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
                Element::Link {
                    link: LinkLocation::Url(url),
                    ..
                },
                Element::Text(suffix),
            ] = container.elements()
            else {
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

fn rewrite_unknown_module_under_anchor<'t>(
    element: &mut Element<'t>,
    active: &mut ActiveScopes<'t>,
    trim_next_break: &mut bool,
) -> bool {
    let Some(position) = active.anchor_position() else {
        return false;
    };
    let Some(name) = unknown_module_error_block_name(element) else {
        return false;
    };
    if matches!(element, Element::Module(_)) {
        *trim_next_break = true;
    }
    let anchor_wrapper = active.scopes[position].wrapper.clone();
    let emphasized_name = Element::Container(Container::new(
        ContainerType::Italics,
        vec![Element::Text(name)],
        AttributeMap::new(),
    ));
    let linked_prefix = anchor_wrapper.wrap(vec![
        Element::Text(Cow::Borrowed("[[module ")),
        emphasized_name,
        Element::Text(Cow::Borrowed("]] No such module, please")),
    ]);
    let empty_anchor = anchor_wrapper.wrap(Vec::new());
    let documentation_link = Element::Link {
        ltype: LinkType::Direct,
        link: LinkLocation::Url(Cow::Borrowed("https://www.wikidot.com/doc:modules")),
        label: LinkLabel::Text(Cow::Borrowed("check available modules")),
        target: Some(AnchorTarget::NewTab),
    };
    let mut attributes = AttributeMap::new();
    attributes.insert("class", Cow::Borrowed("error-block"));
    *element = Element::Container(Container::new(
        ContainerType::Div,
        vec![
            linked_prefix,
            empty_anchor,
            Element::Text(Cow::Borrowed(" ")),
            documentation_link,
            Element::Text(Cow::Borrowed(" and fix this page.")),
        ],
        attributes,
    ));
    active.kill_from(position);
    true
}

fn close_live_anchor<'t>(
    output: &mut Vec<Element<'t>>,
    run: &mut Vec<Element<'t>>,
    active: &mut ActiveScopes<'t>,
    last_run_outer_scope: &mut RunMergeState,
) {
    let Some(position) = active.anchor_position() else {
        return;
    };
    if active.scope_is_pending(position) {
        return;
    }
    let was_scored = active.scope_is_scored(position);
    emit_segment_copies(output, run, active, last_run_outer_scope);
    active.kill_from(position);
    if was_scored {
        active.killed_scored_anchor_closers += 1;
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
            if label_spans.is_empty() {
                return;
            }
            code_block.wikidot_label_spans = label_spans;
            if has_size && wikidot_code_is_highlighted(code_block.language.as_deref()) {
                active.retire_size_scopes();
            }
        }
        Element::Math {
            wikidot_label_spans,
            ..
        } => {
            if let Some(outermost) = label_spans.first() {
                *wikidot_label_spans = vec![outermost.clone()];
            }
            if has_size {
                active.retire_size_scopes();
                *trim_next_break = true;
            }
        }
        Element::TableOfContents { .. } if has_size => {
            active.retire_size_scopes();
            *trim_next_break = true;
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

fn flush_run<'t>(
    output: &mut Vec<Element<'t>>,
    run: &mut Vec<Element<'t>>,
    active: &mut ActiveScopes<'t>,
    last_run_outer_scope: &mut RunMergeState,
) {
    if run.is_empty() {
        return;
    }
    flush_run_wrapped(output, run, active, last_run_outer_scope);
}

fn flush_run_wrapped<'t>(
    output: &mut Vec<Element<'t>>,
    run: &mut Vec<Element<'t>>,
    active: &mut ActiveScopes<'t>,
    last_run_outer_scope: &mut RunMergeState,
) {
    if run.is_empty() {
        return;
    }
    if active.wrap_suppression != ScopeWrapSuppression::Inactive {
        let mut wrapped = mem::take(run);
        if let ScopeWrapSuppression::BeforeOrdinal(watermark) = active.wrap_suppression {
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
        }
        output.extend(wrapped);
        last_run_outer_scope.reset();
        return;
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
            return;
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
            return;
        }
        output.push(next);
        last_run_outer_scope.outer = outer_scope;
        last_run_outer_scope.chain = chain;
        return;
    }
    output.extend(wrapped);
    last_run_outer_scope.reset();
}

fn element_has_real_content(element: &Element<'_>) -> bool {
    match element {
        Element::Text(text) => !text.trim().is_empty(),
        Element::Container(container) => {
            container.elements().iter().any(element_has_real_content)
        }
        Element::Color { elements, .. } => elements.iter().any(element_has_real_content),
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
        Element::Color { elements, .. } => {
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
            && !(container.ctype() == ContainerType::Span
                && (container.attributes().get().contains_key("id")
                    || container
                        .attributes()
                        .get()
                        .contains_key(WIKIDOT_RETAIN_EMPTY_SPAN_MARKER)))
        {
            elements.pop();
            if was_empty_mono && let Some(previous) = elements.last_mut() {
                strip_vanish_run_tail(previous);
            }
        }
        return;
    }
    if let Element::Color {
        elements: inner, ..
    } = last
    {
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
        Element::WikidotBlockFrame {
            attributes,
            children,
            collapsible_link: None,
            ..
        } if attributes.get().is_empty() && children.is_empty()
    )
}

fn is_empty_paragraph(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Container(container)
            if container.ctype() == ContainerType::Paragraph
                && container.elements().is_empty()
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

fn lower_foster<'t>(
    elements: &mut Vec<Element<'t>>,
    valid: &BTreeSet<usize>,
    ordinal: &mut usize,
    active: &mut ActiveScopes<'t>,
    bib: &mut Option<BibliographyLowering<'_, 't>>,
) {
    lower_cell_like_inner(elements, valid, ordinal, active, bib, true);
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
            after_blockquote: false,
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
                Element::WikidotBlockFrame {
                    collapsible_link: Some(link),
                    ..
                } if link.heading.is_some()
            ) || matches!(
                child,
                Element::WikidotBlockFrame { children, .. }
                    if children_have_heading_link(children)
            )
        })
    }

    matches!(
        element,
        Element::WikidotBlockFrame { attributes, children, .. }
            if attributes
                .get()
                .get("class")
                .is_some_and(|class| class.as_ref() == "collapsible-block")
                && children_have_heading_link(children)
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
            after_blockquote: false,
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
            after_blockquote: false,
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

/// An explicit list carrying a post-list inline-scope tail mark
/// (`data-ftml-{span,understrike,format-label}-list-close-tail-*`): the parse
/// layer's record of where live closes (or keeps) the enclosing inline scope
/// after a format pair crossing the list, and where the tail line's break lands.
fn is_tail_marked_list(element: &Element<'_>) -> bool {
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

fn frame_has_empty_scored_anchor_before_code(children: &[Element<'_>]) -> bool {
    children.windows(2).any(|pair| {
        matches!(
            pair,
            [Element::Container(paragraph), Element::Code(_)]
                if paragraph.ctype() == ContainerType::Paragraph
                    && matches!(
                        paragraph.elements(),
                        [
                            Element::Partial(PartialElement::InlineAnchorOpen(attributes, _)),
                            rest @ ..,
                        ] if attributes.get().contains_key(WIKIDOT_SCORE_ANCHOR_ATTRIBUTE)
                            && rest
                                .iter()
                                .all(|e| matches!(e, Element::LineBreak | Element::LineBreaks(_)))
                    )
        )
    })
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

#[inline(never)]
fn is_empty_wikidot_anchor(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Anchor { elements, .. }
            if elements.iter().all(|item| {
                matches!(
                    item,
                    Element::Partial(PartialElement::WikidotEmptyInlineOwner)
                )
            })
    )
}

#[inline(never)]
fn prepare_frame_scored_anchor_block_wrap<'t>(children: &mut [Element<'t>]) -> bool {
    let mut found = false;
    for i in 0..children.len().saturating_sub(1) {
        let next_is_target = matches!(
            &children[i + 1],
            Element::HorizontalRule | Element::Container(_)
        ) && (matches!(&children[i + 1], Element::HorizontalRule)
            || matches!(
                &children[i + 1],
                Element::Container(c) if matches!(c.ctype(), ContainerType::Header(_))
            ));
        if !next_is_target {
            continue;
        }
        let (left, right) = children.split_at_mut(i + 1);
        let Element::Container(p) = &mut left[i] else {
            continue;
        };
        if p.ctype() != ContainerType::Paragraph || !p.attributes().get().is_empty() {
            continue;
        }
        if let Some(last) = p.elements().last()
            && is_empty_wikidot_anchor(last)
            && let Element::Anchor { attributes, .. } = last
        {
            let next_matches_anchor = match &right[0] {
                Element::Container(c) if matches!(c.ctype(), ContainerType::Header(_)) => {
                    c.elements().first().is_some_and(|el| {
                        matches!(el, Element::Anchor { attributes: h_attrs, .. } if h_attrs == attributes)
                    })
                }
                _ => false,
            };
            if next_matches_anchor {
                found = true;
                continue;
            }
        }
        let Some(Element::Partial(PartialElement::InlineAnchorOpen(attrs, _))) =
            p.elements().last()
        else {
            continue;
        };
        if !attrs.get().contains_key(WIKIDOT_SCORE_ANCHOR_ATTRIBUTE) {
            continue;
        }
        found = true;
        let keep_preceding_break = attrs
            .get()
            .contains_key(WIKIDOT_SCORE_KEEP_PRECEDING_BREAK_ATTRIBUTE);
        let elems = p.elements_mut();
        if !keep_preceding_break {
            if elems.len() >= 3
                && matches!(
                    elems[elems.len() - 2],
                    Element::LineBreak | Element::LineBreaks(_)
                )
            {
                let idx = elems.len() - 2;
                elems[idx] = text!(" ");
            } else if elems.len() >= 2
                && matches!(
                    &elems[elems.len() - 2],
                    Element::Text(t) if !t.is_empty() && !t.ends_with(char::is_whitespace)
                )
            {
                let idx = elems.len() - 1;
                elems.insert(idx, text!(" "));
            }
        }
    }
    found
}

#[inline(never)]
fn finalize_frame_scored_anchor_block_wrap<'t>(children: &mut Vec<Element<'t>>) {
    let mut out = Vec::with_capacity(children.len());
    let mut iter = std::mem::take(children).into_iter().peekable();
    let mut saw_wrap = false;
    while let Some(el) = iter.next() {
        let next_is_header_or_hr = iter.peek().is_some_and(|next| {
            matches!(next, Element::HorizontalRule)
                || matches!(
                    next,
                    Element::Container(c) if matches!(c.ctype(), ContainerType::Header(_))
                )
        });
        if let Element::Container(mut p) = el {
            let after_header_or_hr = saw_wrap
                && out.last().is_some_and(|prev| {
                    matches!(prev, Element::HorizontalRule)
                        || matches!(
                            prev,
                            Element::Container(c)
                                if matches!(c.ctype(), ContainerType::Header(_))
                        )
                });
            if after_header_or_hr
                && p.ctype() == ContainerType::Paragraph
                && p.attributes().get().is_empty()
                && !p.elements().is_empty()
            {
                if p.elements().iter().all(|item| {
                    is_empty_wikidot_anchor(item)
                        || matches!(item, Element::Text(t) if t.trim().is_empty())
                }) && p.elements().iter().any(is_empty_wikidot_anchor)
                {
                    if matches!(out.last(), Some(Element::HorizontalRule))
                        && matches!(
                            iter.peek(),
                            Some(Element::Container(next_p))
                                if next_p.ctype() == ContainerType::Paragraph
                                    && next_p.attributes().get().is_empty()
                        )
                        && let Some(Element::Container(mut next_p)) = iter.next()
                    {
                        out.append(next_p.elements_mut());
                    }
                    continue;
                }
                if p.elements().first().is_some_and(is_empty_wikidot_anchor) {
                    let mut elems = std::mem::take(p.elements_mut());
                    while elems.first().is_some_and(is_empty_wikidot_anchor) {
                        elems.remove(0);
                    }
                    out.append(&mut elems);
                    continue;
                }
            }
            if next_is_header_or_hr
                && p.ctype() == ContainerType::Paragraph
                && p.attributes().get().is_empty()
                && p.elements().last().is_some_and(is_empty_wikidot_anchor)
            {
                let next_is_hr = matches!(iter.peek(), Some(Element::HorizontalRule));
                out.append(p.elements_mut());
                saw_wrap = true;
                if next_is_hr && let Some(hr) = iter.next() {
                    out.push(hr);
                    if let Some(Element::Container(mut h)) = iter.next() {
                        if matches!(h.ctype(), ContainerType::Header(_))
                            && h.elements().len() == 1
                            && matches!(
                                h.elements().first(),
                                Some(Element::Anchor { .. })
                            )
                            && let Some(Element::Anchor {
                                elements: mut inner,
                                ..
                            }) = h.elements_mut().pop()
                        {
                            h.elements_mut().append(&mut inner);
                        }
                        out.push(Element::Container(h));
                    }
                }
                continue;
            }
            out.push(Element::Container(p));
            continue;
        }
        if saw_wrap
            && is_empty_wikidot_anchor(&el)
            && out.last().is_some_and(|prev| {
                matches!(prev, Element::HorizontalRule)
                    || matches!(
                        prev,
                        Element::Container(c)
                            if matches!(c.ctype(), ContainerType::Header(_))
                    )
            })
        {
            continue;
        }
        out.push(el);
    }
    *children = out;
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
                    after_blockquote: false,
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
                after_blockquote: false,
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
                            Element::Partial(PartialElement::WikidotEmptyInlineOwner)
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
                if let Some(Element::Anchor { elements, .. }) =
                    container.elements_mut().first_mut()
                    && elements.iter().all(|item| {
                        matches!(
                            item,
                            Element::Partial(PartialElement::WikidotEmptyInlineOwner)
                        )
                    })
                {
                    elements.clear();
                }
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
        Element::WikidotBlockFrame { attributes, .. }
            if attributes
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
        Element::Container(container) if container.ctype() == ContainerType::Div => true,
        Element::Container(container)
            if container.ctype() == ContainerType::Blockquote =>
        {
            false
        }
        _ => outer_drop_empty_inline_owner_paragraph,
    };
    if let Element::Container(container) = element
        && container.ctype() == ContainerType::Align(Alignment::Center)
        && active.all_span_or_size_crossed_enclosing_block()
        && matches!(
            container.elements().first(),
            Some(Element::LineBreaks(count)) if count.get() == 2
        )
    {
        container.elements_mut().remove(0);
    }
    let is_enclosing_block = matches!(element, Element::Collapsible { .. })
        || matches!(
            element,
            Element::Container(container) if container.ctype() == ContainerType::Div
        )
        || matches!(
            element,
            Element::WikidotBlockFrame { attributes, .. }
                if !attributes
                    .get()
                    .get("style")
                    .is_some_and(|style| style.contains("text-align:"))
        );
    if is_enclosing_block {
        active.enclosing_block_depth += 1;
    }
    let had_span_or_size_scope = active.has_span_or_size_scope();
    let has_scored_span_scope = active
        .iter_active_rev()
        .any(|scope| scope.kind == ScopeKind::Span && scope.scored);
    let mut retained_empty_children = Vec::new();
    let mut visit = |children: &mut Vec<Element<'t>>| {
        lowered = true;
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
                    after_blockquote: false,
                },
            );
            saw_empty_inline_owner = effects.saw_empty_inline_owner;
            if had_scored_anchor_block_wrap {
                finalize_frame_scored_anchor_block_wrap(children);
            }
            if is_paragraph && effects.scored_span_closed_anywhere {
                strip_trailing_run_before_newline_tail(children);
            }
        }
        let retain = if is_paragraph {
            saw_empty_inline_owner
                && children.is_empty()
                && !outer_drop_empty_inline_owner_paragraph
        } else {
            saw_empty_inline_owner
                && !children.is_empty()
                && all_whitespace_text(children)
        };
        retained_empty_children.push(retain);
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
                                        )
                                    )
                                })
                        )
            )
        {
            if let Element::Container(inner_bq) = &mut children[1] {
                inner_bq.elements_mut().remove(0);
            }
            if let Element::Container(mut p) = children.remove(0) {
                let mut unwrapped = std::mem::take(p.elements_mut());
                unwrapped.append(children);
                *children = unwrapped;
            }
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
        if frame_children
            && *trim_next_break
            && matches!(children.last(), Some(Element::Module(_)))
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
                        Element::WikidotBlockFrame { attributes, .. }
                            if attributes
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
    if let Element::Collapsible {
        elements,
        unfolded_tail_start: start_slot @ Some(_),
        ..
    } = element
        && let Some(split) = lowered_row_suffix_split(elements)
    {
        *start_slot = Some(split);
    }
    if let Element::WikidotBlockFrame {
        outer_close_eof: true,
        children,
        ..
    } = element
    {
        fix_outer_close_eof_breaks(children, frame_post_list_close);
    }
    lowered
}

fn mark_retained_empty_list_items<'t>(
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
    elements.push(Element::Container(Container::new(
        ContainerType::HeadingLabel,
        label,
        AttributeMap::new(),
    )));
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
        Element::Anchor { elements, .. }
        | Element::Collapsible { elements, .. }
        | Element::Color { elements, .. }
        | Element::Include { elements, .. } => visit(elements),
        Element::WikidotBlockFrame { children, .. } => visit(children),
        Element::List { items, .. } => {
            for item in items {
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
        Element::Anchor { elements, .. }
        | Element::Collapsible { elements, .. }
        | Element::Color { elements, .. }
        | Element::Include { elements, .. } => visit(elements),
        Element::WikidotBlockFrame { children, .. } => visit(children),
        Element::List { items, .. } => {
            for item in items {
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
                                    elements.push(Element::Container(Container::new(
                                        ContainerType::Paragraph,
                                        seg,
                                        AttributeMap::new(),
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
                                        elements.push(Element::Container(
                                            Container::new(
                                                ContainerType::Paragraph,
                                                seg,
                                                AttributeMap::new(),
                                            ),
                                        ));
                                    } else {
                                        elements.extend(seg);
                                    }
                                }
                            } else if !is_scored || nested || has_loose_tail {
                                let tail = elements.split_off(tail_start);
                                if !already_double_break {
                                    elements.push(Element::LineBreak);
                                }
                                elements.push(Element::Container(Container::new(
                                    ContainerType::Paragraph,
                                    tail,
                                    AttributeMap::new(),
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
                        if !tail.is_empty() {
                            elements.extend(tail);
                        }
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
    note_head: Option<usize>,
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
    Element::Container(Container::new(
        ContainerType::Header(Heading {
            level: heading.level,
            has_toc: false,
        }),
        elements,
        attributes,
    ))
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
    div_crossed_notes: BTreeSet<usize>,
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
            div_crossed_notes: BTreeSet::new(),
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
                self.top().extend(tail);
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
            let element = Element::Container(Container::new(
                ContainerType::Header(Heading {
                    level: state.heading.level,
                    has_toc: false,
                }),
                frame.children,
                frame.attributes,
            ));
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
                self.stack.push(WikidotFrameBuild {
                    head,
                    attributes,
                    children: Vec::new(),
                    scored_div: scored,
                    link: None,
                    note_head: None,
                    outer_close_eof,
                });
            }
            WikidotBlockShell::Note {
                head,
                outer_close_eof,
            } => {
                self.note_opens.insert(head);
                self.stack.push(WikidotFrameBuild {
                    head,
                    attributes: wikidot_frame_attributes(&[("class", "wiki-note")]),
                    children: Vec::new(),
                    scored_div: false,
                    link: None,
                    note_head: Some(head),
                    outer_close_eof,
                });
            }
            WikidotBlockShell::Align {
                head,
                alignment,
                outer_close_eof,
            } => {
                self.stack.push(WikidotFrameBuild {
                    head,
                    attributes: wikidot_frame_attributes(&[(
                        "style",
                        alignment.wd_html_style(),
                    )]),
                    children: Vec::new(),
                    scored_div: false,
                    link: None,
                    note_head: None,
                    outer_close_eof,
                });
            }
            WikidotBlockShell::Collapsible {
                head,
                start_open,
                show_text,
                hide_text,
                show_top,
                show_bottom,
                reopen_heading,
                outer_close_eof,
            } => {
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
                    note_head: None,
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
                        note_head: None,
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
                    note_head: None,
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
                            note_head: None,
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
                    note_head: None,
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
        self.top().push(Element::WikidotBlockFrame {
            attributes,
            children: Vec::new(),
            collapsible_link: Some(link),
            omit_close: false,
            outer_close_eof: false,
        });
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
                ..
            } => {
                if !scored && self.stack.is_empty() {
                    self.strip_paragraph_before_close(trailing_raw);
                    if matches!(
                        self.top().as_slice(),
                        [
                            ..,
                            Element::WikidotBlockFrame { attributes, .. },
                            Element::LineBreak,
                        ] if attributes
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
                // A div close that crosses a note frame marks it: the
                // note's own closer line will arrive orphaned, and live
                // eats its break (W17).
                if let Some(head) = self.stack.last().and_then(|frame| frame.note_head) {
                    self.div_crossed_notes.insert(head);
                }
                // g10res: a crossed-tail terminator keeps the frame's
                // trailing break (u-second-frame probe).
                self.pop_frame(keep_break);
            }
            WikidotBlockCloseKind::CollapsibleCrossedBottom { head, .. } => {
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
                        if let Some(Element::WikidotBlockFrame {
                            collapsible_link: Some(link),
                            ..
                        }) = self.top().last_mut()
                        {
                            link.spans.push(AttributeMap::new());
                        }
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
                self.strip_paragraph_before_close(WikidotTrailingRawShape::Other);
                // A note frame that a div close crossed early leaves this
                // closer line orphaned; live eats its break too — but only
                // when nothing else is open (a div still open around the
                // note keeps its own break).
                let div_crossed =
                    self.div_crossed_notes.contains(&head) && self.stack.is_empty();
                if self.note_opens.remove(&head) {
                    self.pop_frame(false);
                }
                if div_crossed {
                    self.div_crossed_notes.remove(&head);
                    self.swallow_next_orphan_break = true;
                }
            }
            WikidotBlockCloseKind::Align { .. } => {
                self.strip_paragraph_before_close(WikidotTrailingRawShape::Other);
                self.pop_frame(false);
            }
            WikidotBlockCloseKind::BibliographyCrossed { frames, .. } => {
                for _ in 0..frames {
                    self.pop_frame(false);
                    if let Some(Element::WikidotBlockFrame { omit_close, .. }) =
                        self.top().last_mut()
                    {
                        *omit_close = true;
                    }
                }
            }
        }
    }

    fn strip_paragraph_before_close(&mut self, trailing_raw: WikidotTrailingRawShape) {
        let emptied = match self.top().last_mut() {
            Some(Element::Container(container))
                if container.ctype() == ContainerType::Paragraph =>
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
        if let Some(Element::Container(container)) = paragraph {
            let children = container.elements().to_vec();
            self.top().extend(children);
        }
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
        let wrapped = Element::Container(Container::new(
            ContainerType::Paragraph,
            std::mem::take(children),
            AttributeMap::new(),
        ));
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
        let element = Element::WikidotBlockFrame {
            attributes: frame.attributes,
            children: frame.children,
            collapsible_link: frame.link,
            omit_close,
            outer_close_eof: frame.outer_close_eof,
        };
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
                                head,
                                hide_text: close.hide_text.clone(),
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
                return;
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
            let element = Element::WikidotBlockFrame {
                attributes: frame.attributes,
                children: frame.children,
                collapsible_link: frame.link,
                omit_close: false,
                outer_close_eof: frame.outer_close_eof,
            };
            self.top().push(element);
            self.top().extend(suffix);
        }
    }

    fn finish(mut self) -> Vec<Element<'t>> {
        if let Some(state) = self.reopen.take()
            && let Some(frame) = self.heading_frame.take()
            && (state.heading.id.is_some() || !frame.children.is_empty())
        {
            let element = Element::Container(Container::new(
                ContainerType::Header(Heading {
                    level: state.heading.level,
                    has_toc: false,
                }),
                frame.children,
                frame.attributes,
            ));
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
            let omit_close = (self.config.at_root && !frame.outer_close_eof)
                || self.omit_close_heads.contains(&frame.head);
            Self::wrap_note_frame_children(&frame.attributes, &mut frame.children);
            let suffix = self.take_row_suffix(&mut frame);
            if frame.link.is_none() && !frame.scored_div {
                form_wikidot_frame_paragraphs(&mut frame.children);
            }
            let element = Element::WikidotBlockFrame {
                attributes: frame.attributes,
                children: frame.children,
                collapsible_link: None,
                omit_close,
                outer_close_eof: frame.outer_close_eof,
            };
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
        return;
    };
    let literal_end = closer_literal_text_len(elements);
    if literal_end == 0 {
        return;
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
                for item in items {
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

fn subtree_has_color<'t>(elements: &[Element<'t>]) -> bool {
    for element in elements {
        if matches!(element, Element::Color { .. }) {
            return true;
        }
        if let Some(children) = subtree_children(element)
            && subtree_has_color(children)
        {
            return true;
        }
    }
    false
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
                *c = Container::new(ContainerType::Size, elements, attrs.clone());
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
                *c = Container::new(ContainerType::Size, inner, attrs.clone());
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
                if let Some(inner) = single.pop() {
                    **element = inner;
                }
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
            out.extend(Vec::<Element<'t>>::from(container));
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

/// Anchor-wrap follow-up (item 82): when an inline anchor scope crosses the
/// `outer_close_eof` frame close, live's post-list wrapper carries one break
/// more than the plain shape — closer line + block end + the anchor's
/// continuation — i.e. 3 breaks after the closer literal (saved pages
/// `muse-probe-fu82-aw-anchor-wrap` div and note, `aw2-cross-second-list`,
/// `aw3-cross-h2`, and the literal-trail forms `aw2-cross-trail`,
/// `aw2-cross-blank`, `aw3-cross-blankfollower`, `aw3-cross-second-trail`
/// — all with one break as lowered). An outer span/size scope open over the
/// heading absorbs the anchor break back to 2 (`aw3-cross-outerspan`,
/// `aw3-cross-outersize`, already lowered correctly), so this no-ops under
/// `outer_scope`.
///
/// The crossing anchor is recognised structurally: libtidy keeps the inline
/// stack across block boundaries, and the block boundary at the frame drops
/// the anchor scope into a continuation element ahead of the reduced list
/// (directly for a pre-frame anchor, or in the frame's leading paragraph for
/// an anchor opened inside the frame). Shapes where the anchor closes inside
/// the frame do not carry an anchor ahead of the list (the close is at or
/// after the list). The gate is additionally limited to the lowered wrapper
/// state of exactly one trailing break, which is the shape whose block-end
/// break the anchor continuation has already consumed; other lowered counts
/// are left to R2 and recorded as residuals (see RESULTS).
fn fix_crossing_anchor_breaks<'t>(
    children: &mut [Element<'t>],
    anchor: usize,
    outer_scope: bool,
) -> bool {
    if outer_scope {
        return false;
    }
    let crossing_anchor = children[..anchor].iter().any(tree_contains_anchor_element);
    if !crossing_anchor {
        return false;
    }
    const TARGET: usize = 3;
    let Some(index) = children[anchor + 1..].iter().rposition(|element| {
        matches!(
            element,
            Element::Container(container)
                if matches!(container.ctype(), ContainerType::Span | ContainerType::Size)
                    && closer_literal_end_index(container.elements()).is_some()
        )
    }) else {
        return false;
    };
    let index = anchor + 1 + index;
    let Element::Container(container) = &mut children[index] else {
        return false;
    };
    let elements = container.elements_mut();
    let Some(literal_end) = closer_literal_end_index(elements) else {
        return false;
    };
    let mut breaks = 0usize;
    for element in &elements[literal_end..] {
        match element {
            Element::LineBreak => breaks += 1,
            Element::LineBreaks(count) => breaks += count.get() as usize,
            Element::Text(text) if text.trim().is_empty() => {}
            _ => return false,
        }
    }
    // Exactly one trailing break is the lowered state whose block-end break
    // the anchor continuation has already consumed. Two breaks are either the
    // anchor-close-inside-frame shape (live dissolves the wrapper) or the
    // content-after-frame shape; both are recorded as residuals, not forced.
    if breaks != 1 {
        return false;
    }
    for _ in breaks..TARGET {
        elements.push(Element::LineBreak);
    }
    true
}

fn tree_contains_anchor_element(element: &Element<'_>) -> bool {
    if matches!(element, Element::Anchor { .. }) {
        return true;
    }
    let mut found = false;
    visit_children(element, &mut |children| {
        if !found && children.iter().any(tree_contains_anchor_element) {
            found = true;
        }
    });
    found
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
        return false;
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
        Element::Color { elements, .. } => elements_have_closer_literal(elements),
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
            Vec::<Element<'t>>::from(c)
        }
        Element::Container(mut c) if c.ctype() == ContainerType::Paragraph => {
            dissolve_span_children(c.elements_mut());
            vec![Element::Container(c)]
        }
        Element::List { .. } => {
            let mut element = element;
            if let Element::List { items, .. } = &mut element {
                dissolve_list_items(items);
            }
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
                out.extend(Vec::<Element<'_>>::from(c));
            }
            Element::Container(mut c) if c.ctype() == ContainerType::Paragraph => {
                dissolve_span_children(c.elements_mut());
                out.push(Element::Container(c));
            }
            Element::List { .. } => {
                let mut element = element;
                if let Element::List { items, .. } = &mut element {
                    dissolve_list_items(items);
                }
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
            Element::WikidotBlockFrame {
                children,
                collapsible_link: None,
                ..
            } => children.iter().all(is_void),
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
        if !run.is_empty() {
            // Live Wikidot keeps runs containing an unaligned `[[image ...]]`
            // unwrapped inside `[[=]]`, `[[>]]`, `[[<]]`, `[[==]]`, and `[[div]]`
            // even when followed by a heading (pinned on live sandbox
            // `ftml-2408-align-img-20261208-115236-28b7dcb2`, rev 0 / 1548880107).
            if run.iter().any(
                crate::parsing::paragraph::ParagraphStack::wikidot_element_contains_unaligned_image,
            ) {
                out.append(run);
            } else {
                out.push(Element::Container(Container::new(
                    ContainerType::Paragraph,
                    mem::take(run),
                    AttributeMap::new(),
                )));
            }
        }
        run.clear();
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
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn render_wikidot(source: &str) -> String {
        use crate::render::{Render, html::HtmlRender};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:#?}");
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn wikidot_inline_scopes_reopen_in_paragraphs_after_separators() {
        for (source, expected) in [
            (
                "[[size 120%]]A\n====\nB[[/size]]",
                concat!(
                    r#"<p><span style="font-size:120%;">A</span></p>"#,
                    r#"<div class="content-separator" style="display: none:"></div>"#,
                    r#"<p><span style="font-size:120%;">B</span></p>"#,
                ),
            ),
            (
                "[[size 120%]]A\n----\nB[[/size]]",
                concat!(
                    r#"<p><span style="font-size:120%;">A</span></p>"#,
                    "<hr>",
                    r#"<p><span style="font-size:120%;">B</span></p>"#,
                ),
            ),
            (
                "[[span]]A\n====\nB[[/span]]",
                concat!(
                    "<p><span>A</span></p>",
                    r#"<div class="content-separator" style="display: none:"></div>"#,
                    "<p><span>B</span></p>",
                ),
            ),
            (
                "[[span]]A\n----\nB[[/span]]",
                "<p><span>A</span></p><hr><p><span>B</span></p>",
            ),
        ] {
            assert_eq!(render_wikidot(source), expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_nested_span_edge_spaces_keep_outer_span_whole() {
        for (source, expected) in [
            (
                "[[span class=\"set category\"]][[span class=\"name\"]] category [[/span]][[span class=\"value\"]] _default [[/span]][[/span]]",
                concat!(
                    "<p>",
                    "<span class=\"set category\">",
                    "<span class=\"name\">category</span>",
                    " ",
                    "<span class=\"value\">_default</span>",
                    "</span>",
                    "</p>",
                ),
            ),
            (
                "Record:[[span class=\"set category\"]][[span class=\"name\"]] category [[/span]][[span class=\"value\"]] _default [[/span]][[/span]]",
                concat!(
                    "<p>",
                    "Record: ",
                    "<span class=\"set category\">",
                    "<span class=\"name\">category</span>",
                    " ",
                    "<span class=\"value\">_default</span>",
                    "</span>",
                    "</p>",
                ),
            ),
            (
                "Record:[[span class=\"set comments\"]][[span class=\"name\"]] comments [[/span]][[span class=\"value\"]] 0 [[/span]][[/span]]",
                concat!(
                    "<p>",
                    "Record: ",
                    "<span class=\"set comments\">",
                    "<span class=\"name\">comments</span>",
                    " ",
                    "<span class=\"value\">0</span>",
                    "</span>",
                    "</p>",
                ),
            ),
        ] {
            assert_eq!(render_wikidot(source), expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_nested_span_and_size_edge_spaces_hoist_like_live() {
        for (source, expected) in [
            (
                "[[size 150%]]裏海[[span class=\"rt\"]]うらうみ [[/span]][[/size]]志緒",
                "<p><span style=\"font-size:150%;\">裏海<span class=\"rt\">うらうみ</span></span> 志緒</p>",
            ),
            (
                "[[size 150%]][[size 80%]] B[[/size]][[/size]]C",
                "<p><span style=\"font-size:150%;\"><span style=\"font-size:80%;\">B</span></span>C</p>",
            ),
            (
                "[[span class=\"ruby\"]][[size 80%]] B[[/size]][[/span]]C",
                "<p><span class=\"ruby\"><span style=\"font-size:80%;\">B</span></span>C</p>",
            ),
            (
                "X[[span class=\"ruby\"]][[span class=\"rt\"]] B[[/span]][[/span]]C",
                "<p>X <span class=\"ruby\"><span class=\"rt\">B</span></span>C</p>",
            ),
            (
                "X[[span class=\"ruby\"]][[size 80%]] B[[/size]][[/span]]C",
                "<p>X <span class=\"ruby\"><span style=\"font-size:80%;\">B</span></span>C</p>",
            ),
            (
                "X[[size 150%]][[size 80%]] B[[/size]][[/size]]C",
                "<p>X <span style=\"font-size:150%;\"><span style=\"font-size:80%;\">B</span></span>C</p>",
            ),
            (
                "**foo [[span class=\"rt\"]]bar [[/span]]**baz",
                "<p><strong>foo <span class=\"rt\">bar</span></strong> baz</p>",
            ),
            (
                "**foo [[size 80%]]bar [[/size]]**baz",
                "<p><strong>foo <span style=\"font-size:80%;\">bar</span></strong> baz</p>",
            ),
            (
                "##red|foo [[span class=\"rt\"]]bar [[/span]]##baz",
                "<p><span style=\"color: red\">foo <span class=\"rt\">bar</span></span> baz</p>",
            ),
        ] {
            assert_eq!(render_wikidot(source), expected, "{source:?}");
        }
        let size_fn = render_wikidot(
            "[[size 150%]]裏海[[span class=\"rt\"]]うらうみ [[/span]][[/size]][[footnote]]note[[/footnote]]",
        );
        assert!(
            size_fn.starts_with(
                "<p><span style=\"font-size:150%;\">裏海<span class=\"rt\">うらうみ</span></span> <sup class=\"footnoteref\">"
            ),
            "{size_fn}"
        );
        let bold_fn = render_wikidot(
            "**foo [[span class=\"rt\"]]bar [[/span]]**[[footnote]]note[[/footnote]]",
        );
        assert!(
            bold_fn.starts_with(
                "<p><strong>foo <span class=\"rt\">bar</span></strong> <sup class=\"footnoteref\">"
            ),
            "{bold_fn}"
        );
    }

    #[test]
    fn repeated_separator_scope_restarts_stay_bounded() {
        let unit = "[[size 120%]]A\n====\nB[[/size]]\n";
        let source = unit.repeat(1_024);
        crate::reset_work();
        let html = render_wikidot(&source);
        assert_eq!(html.matches("content-separator").count(), 1_024, "{html}");
        assert_eq!(html.matches("font-size:120%").count(), 2_048, "{html}");
        assert!(
            crate::work_within_linear_bound(256, 4096),
            "work {} exceeded linear bound for {} input bytes",
            crate::work_units(),
            crate::input_bytes(),
        );
    }

    #[test]
    fn lowering_traverses_partial_list_items_without_paragraph_safety_checks() {
        let mut elements = vec![Element::Partial(PartialElement::ListItem(
            ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: vec![
                    Element::Partial(PartialElement::InlineSizeOpen(
                        cow!("170%"),
                        cow!(""),
                        None,
                    )),
                    text!("partial body"),
                    Element::Partial(PartialElement::InlineSizeClose(cow!("[[/size]]"))),
                ],
            },
        ))];

        lower_wikidot_inline_size_scopes(&mut elements);

        let Element::Partial(PartialElement::ListItem(ListItem::Elements {
            elements: nested,
            ..
        })) = &elements[0]
        else {
            panic!("partial list item was not preserved: {elements:#?}");
        };
        let Element::Container(container) = &nested[0] else {
            panic!("inline size scope was not lowered: {nested:#?}");
        };
        assert_eq!(container.ctype(), ContainerType::Size);
        assert_eq!(container.elements(), &[text!("partial body")]);
    }

    #[test]
    fn legacy_parse_reports_malformed_list_cell_without_panicking() {
        let source = "[[size 170%]]heading[[/size]]\n* [[/cell]]\n";
        let tokens = crate::tokenize(source);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let (tree, errors) = crate::parse(&tokens, &page_info, &settings).into();

        assert!(!tree.elements.is_empty());
        assert!(!errors.is_empty());
        assert!(
            format!("{errors:#?}").contains("NoRulesMatch"),
            "{errors:#?}",
        );
    }

    #[test]
    fn lowering_caps_active_inline_scope_depth() {
        let mut elements = Vec::new();
        for _ in 0..(MAX_ACTIVE_INLINE_SCOPES + 1) {
            elements.push(Element::Partial(PartialElement::InlineSizeOpen(
                cow!("font-size: larger;"),
                cow!(""),
                None,
            )));
        }
        elements.push(text!("bounded"));
        for _ in 0..(MAX_ACTIVE_INLINE_SCOPES + 1) {
            elements.push(Element::Partial(PartialElement::InlineSizeClose(cow!(
                "[[/size]]"
            ))));
        }

        lower_wikidot_inline_size_scopes(&mut elements);

        assert_eq!(
            max_inline_scope_container_depth(&elements),
            MAX_ACTIVE_INLINE_SCOPES
        );
    }

    #[test]
    fn size_close_at_sequence_end_drops_trailing_space() {
        let mut elements = vec![Element::Container(Container::new(
            ContainerType::Paragraph,
            vec![
                Element::Partial(PartialElement::InlineSizeOpen(
                    cow!("font-size:0%;"),
                    cow!(""),
                    None,
                )),
                text!("literal"),
                text!(" "),
                Element::Partial(PartialElement::InlineSizeClose(cow!("[[/size]]"))),
            ],
            AttributeMap::new(),
        ))];

        lower_wikidot_inline_size_scopes(&mut elements);

        let [Element::Container(paragraph)] = elements.as_slice() else {
            panic!("expected one paragraph: {elements:#?}");
        };
        let [Element::Container(container)] = paragraph.elements() else {
            panic!("expected only a lowered size container: {paragraph:#?}");
        };
        assert_eq!(container.ctype(), ContainerType::Size);
        assert_eq!(container.elements(), &[text!("literal")]);
    }

    #[test]
    fn lowering_caps_mixed_inline_scope_depth() {
        let kinds = (0..(MAX_ACTIVE_INLINE_SCOPES + 2))
            .map(|index| {
                if index % 2 == 0 {
                    ScopeKind::Size
                } else {
                    ScopeKind::Span
                }
            })
            .collect::<Vec<_>>();
        let mut elements = Vec::new();
        for kind in &kinds {
            match kind {
                ScopeKind::Size => {
                    elements.push(Element::Partial(PartialElement::InlineSizeOpen(
                        cow!("font-size: larger;"),
                        cow!(""),
                        None,
                    )))
                }
                ScopeKind::Span => elements.push(Element::Partial(
                    PartialElement::InlineSpanOpen(AttributeMap::new(), cow!(""), false),
                )),
                ScopeKind::Format(_) | ScopeKind::Color | ScopeKind::Anchor => {
                    unreachable!()
                }
            }
        }
        elements.push(text!("mixed bounded"));
        for kind in kinds.iter().rev() {
            match kind {
                ScopeKind::Size => {
                    elements.push(Element::Partial(PartialElement::InlineSizeClose(
                        cow!("[[/size]]"),
                    )));
                }
                ScopeKind::Span => elements.push(Element::Partial(
                    PartialElement::InlineSpanClose(cow!("[[/span]]")),
                )),
                ScopeKind::Format(_) | ScopeKind::Color | ScopeKind::Anchor => {
                    unreachable!()
                }
            }
        }

        lower_wikidot_inline_size_scopes(&mut elements);

        assert_eq!(
            max_inline_scope_container_depth(&elements),
            MAX_ACTIVE_INLINE_SCOPES
        );
    }

    #[test]
    fn unmatched_over_limit_inline_scopes_fail_closed() {
        let mut elements = Vec::new();
        for _ in 0..(MAX_ACTIVE_INLINE_SCOPES + 1) {
            elements.push(Element::Partial(PartialElement::InlineSizeOpen(
                cow!("font-size: larger;"),
                cow!(""),
                None,
            )));
        }
        elements.push(text!("unmatched"));

        lower_wikidot_inline_size_scopes(&mut elements);

        assert_eq!(elements, vec![text!("unmatched")]);
        assert_eq!(max_inline_scope_container_depth(&elements), 0);
    }

    #[test]
    fn wikidot_emptied_div_keeps_single_preceding_newline_and_companions_vanish() {
        assert_eq!(
            render_wikidot(
                "[[div]]\nnewlines\n[[/div]]\n\n[[div]][[/div]]\n\n[[div]]\n[[/div]]\n\n[[div]]\napple\nbanana\n[[/div]]"
            ),
            "<div><p>newlines</p></div>\n[[div]][[/div]]\n<div><p>apple<br />\nbanana</p></div>"
        );
        assert_eq!(render_wikidot(": \n[[div]]\n[[/div]]"), "");
        assert_eq!(
            render_wikidot("[[div]]\n[[span]]\n= [[/span]]\n[[/div]]"),
            ""
        );
    }

    #[test]
    fn wikidot_empty_construct_retention_shapes() {
        let cases = [
            ("1_raw", "@@@@", ""),
            ("2_space_backslash", " \\", "<br />\n"),
            ("3_empty_span", "[[span class=\"foo\"]][[/span]]", ""),
            ("4_space_comment", " [!-- --]", "<p></p>"),
            (
                "5_quote_commas",
                "> ,,,,",
                "<blockquote><p></p></blockquote>",
            ),
            ("6_list_empty_interp", "* {{ }}", "<ul>\n<li></li>\n</ul>"),
            ("7_quote_empty_list", "> * ", "<blockquote></blockquote>"),
            ("quote_raw", "> @@@@", "<blockquote><p></p></blockquote>"),
            (
                "quote_commas_then_text",
                "> ,,,,\n\nafter",
                "<blockquote><p></p></blockquote><p>after</p>",
            ),
            (
                "quote_commas_then_unquoted_comment",
                "> ,,,,\n\n[!-- --]",
                "<blockquote><p></p></blockquote>",
            ),
            (
                "quote_empty_list_then_text",
                "> * \n\nafter",
                "<blockquote></blockquote><p>after</p>",
            ),
            ("bare_comment", "[!-- --]", ""),
            ("bare_list_marker", "* ", ""),
            ("bare_backslash", "\\", ""),
        ];
        let mut diffs = Vec::new();
        for (name, input, expected) in cases {
            let actual = render_wikidot(input);
            if actual != expected {
                diffs.push(format!(
                    "{name} ({input:?}): actual={actual:?} expected={expected:?}"
                ));
            }
        }
        assert!(diffs.is_empty(), "mismatches:\n{}", diffs.join("\n"));
    }

    fn max_inline_scope_container_depth(elements: &[Element<'_>]) -> usize {
        elements
            .iter()
            .map(|element| match element {
                Element::Container(container)
                    if matches!(
                        container.ctype(),
                        ContainerType::Size | ContainerType::Span
                    ) =>
                {
                    1 + max_inline_scope_container_depth(container.elements())
                }
                Element::Container(container) => {
                    max_inline_scope_container_depth(container.elements())
                }
                _ => 0,
            })
            .max()
            .unwrap_or(0)
    }

    #[test]
    fn list_item_blank_line_markers_are_stripped_from_returned_tree() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[span]][[ul]][[li]]a\n\nb[[/li]][[/ul]]c[[/span]]";
        let tokenization = crate::tokenize(source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        let json = serde_json::to_string(&tree).expect("tree should serialize");
        assert!(
            !json.contains(crate::tree::WIKIDOT_LIST_ITEM_BLANK_LINE_MARKER),
            "{json}",
        );
    }

    #[test]
    fn is_break_only_span_matches_shallow_non_empty_break_spans_only() {
        let span = |elements| {
            Element::Container(Container::new(
                ContainerType::Span,
                elements,
                AttributeMap::new(),
            ))
        };

        assert!(is_break_only_span(&span(vec![Element::LineBreak])));
        assert!(!is_break_only_span(&span(vec![])));
        assert!(!is_break_only_span(&span(vec![text!(" ")])));
        assert!(!is_break_only_span(&span(vec![span(vec![
            Element::LineBreak
        ])])));
    }

    #[test]
    fn wikidot_trailing_space_before_pruned_ws_span_preserved_in_inline_wrapper() {
        assert_eq!(
            render_wikidot("**a [[span]] [[/span]]**"),
            "<p><strong>a </strong></p>"
        );
        assert_eq!(
            render_wikidot("**a [[span class=\"x\"]] [[/span]]**"),
            "<p><strong>a </strong></p>"
        );
        assert_eq!(render_wikidot("**[[span]] [[/span]]**"), "");
        assert_eq!(render_wikidot("a **[[span]] [[/span]]** b"), "<p>a b</p>");
        assert_eq!(
            render_wikidot("**[[span]] [[/span]] a**"),
            "<p><strong>a</strong></p>"
        );

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("**a [[span]] [[/span]]**");
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        let json = serde_json::to_string(&tree).expect("tree should serialize");
        assert!(
            !json.contains(WIKIDOT_PRESERVE_TRAILING_SPACE_MARKER),
            "{json}",
        );
    }

    #[test]
    fn wikidot_anchor_trailing_space_hoists_past_enclosing_inline_delimiters() {
        assert_eq!(
            render_wikidot("**[[a]]x [[/a]]**b"),
            "<p><strong><a href=\"\">x</a></strong> b</p>"
        );
        assert_eq!(
            render_wikidot("//[[a]]x [[/a]]//b"),
            "<p><em><a href=\"\">x</a></em> b</p>"
        );
        assert_eq!(
            render_wikidot("**[[a href=\"http://example.com\"]]x [[/a]]**b"),
            "<p><strong><a href=\"http://example.com\">x</a></strong> b</p>"
        );
        assert_eq!(
            render_wikidot(
                "__[[a]]x [[/a]]__b --[[a]]x [[/a]]--b ^^[[a]]x [[/a]]^^b ,,[[a]]x [[/a]],,b"
            ),
            "<p><span style=\"text-decoration: underline;\"><a href=\"\">x</a></span> b <span style=\"text-decoration: line-through;\"><a href=\"\">x</a></span> b <sup><a href=\"\">x</a></sup> b <sub><a href=\"\">x</a></sub> b</p>"
        );
        assert_eq!(
            render_wikidot("**[[a]]x [[/a]]**, //[[a]]x [[/a]]//."),
            "<p><strong><a href=\"\">x</a></strong> , <em><a href=\"\">x</a></em> .</p>"
        );
        assert_eq!(
            render_wikidot("a{{[[a]]x [[/a]]}}b"),
            "<p>a<tt><a href=\"\">x</a></tt> b</p>"
        );
        assert_eq!(
            render_wikidot("a##red|[[a]]x [[/a]]##b"),
            "<p>a<span style=\"color: red\"><a href=\"\">x</a></span> b</p>"
        );
        assert_eq!(
            render_wikidot("**[[a]]x [[/a]]**"),
            "<p><strong><a href=\"\">x</a></strong></p>"
        );
    }

    #[test]
    fn wikidot_scored_span_after_horizontal_rule_stays_unwrapped() {
        use crate::render::{Render, html::HtmlRender};

        assert_eq!(
            render_wikidot("----\n\n[[span_]]before-ul[[/span]]\n\n* item"),
            "<hr><span>before-ul</span>* item"
        );
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut witness = "[[span_]]before-h[[/span]]\n\n+ Heading\n\n[[span_]]before-hr[[/span]]\n\n----\n\n[[span_]]before-ul[[/span]]\n\n* item\n\n[[span_]]before-tbl[[/span]]\n\n|| a || b ||".to_owned();
        crate::preprocess_for_layout(&mut witness, settings.layout);
        let tokenization = crate::tokenize(&witness);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        assert_eq!(
            HtmlRender.render(&tree, &page_info, &settings).body,
            "<span>before-h</span><h1 id=\"toc0\"><span>Heading</span></h1><span>before-hr</span><hr><span>before-ul</span>* item<span>before-tbl</span>|| a || b ||"
        );
        assert_eq!(
            render_wikidot("[[span_]]before-hr[[/span]]\n\n----\n\npara"),
            "<span>before-hr</span><hr><p>para</p>"
        );
        assert_eq!(
            render_wikidot("[[span_]]foo[[/span]] \n\n+ Heading"),
            "<p><span>foo</span></p><h1 id=\"toc0\"><span>Heading</span></h1>"
        );
    }

    #[test]
    fn wikidot_scored_anchor_whitespace_only_body_after_break_stays_unspaced() {
        assert_eq!(
            render_wikidot("foo\n\n[[a_ href=\"#x\"]] [[/a]]"),
            "foo<a href=\"#x\"></a>"
        );
        assert_eq!(
            render_wikidot("foo\n\n[[a_ href=\"#x\"]] \t [[/a]]"),
            "foo<a href=\"#x\"></a>"
        );
        assert_eq!(
            render_wikidot("foo\n[[a_ href=\"#x\"]] [[/a]]"),
            "foo<a href=\"#x\"></a>"
        );
        assert_eq!(
            render_wikidot("foo\n\n[[a_ href=\"#x\"]] bar[[/a]]"),
            "foo <a href=\"#x\">bar</a>"
        );
    }

    #[test]
    fn wikidot_scored_anchor_multipara_closing_segment_stays_bare() {
        assert_eq!(
            render_wikidot("[[a_ href=\"#top\"]]\na\n\nb\n[[/a]]"),
            "<p><a href=\"#top\">a</a></p><a href=\"#top\">b</a>"
        );
        assert_eq!(
            render_wikidot("[[a_ href=\"#top\"]]\na\n\nb\n\nc\n[[/a]]"),
            "<p><a href=\"#top\">a</a></p><p><a href=\"#top\">b</a></p><a href=\"#top\">c</a>"
        );
        assert_eq!(
            render_wikidot("[[a_ href=\"#top\"]] \na\n\nb\n[[/a]]"),
            "<p><a href=\"#top\">a</a></p><a href=\"#top\">b</a>"
        );
        assert_eq!(
            render_wikidot("[[a_ href=\"#sp\"]]trail-sp[[/a]] \n\nafter"),
            "<p><a href=\"#sp\">trail-sp</a></p><p>after</p>"
        );
        assert_eq!(
            render_wikidot(
                "[[collapsible show=\"s\" hide=\"h\"]]\n[[a_ href=\"#c\"]]\na\n\nb\n[[/a]]\n[[/collapsible]]"
            ),
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">s</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">h</a></div><div class=\"collapsible-block-content\"><p><a href=\"#c\">a</a></p><p><a href=\"#c\">b</a></p></div></div></div>"
        );
    }

    #[test]
    fn wikidot_nested_scored_anchor_around_table_keeps_trailing_text_bare() {
        assert_eq!(
            render_wikidot(
                "[[a_ href=\"/start\"]]\n[[a_ href=\"/start\"]][[table]]\n[[row]][[cell]]x[[/cell]][[/row]]\n[[/table]]\n[[/a]] y[[/a]]"
            ),
            "<p><a href=\"/start\"></a><a href=\"/start\"></a></p><table>\n<tr>\n<td>x</td>\n</tr>\n</table>\ny"
        );
        assert_eq!(
            render_wikidot(
                "[[a_ href=\"/start\"]]  \n[[a_ href=\"/start\"]][[table]]\n[[row]][[cell]]x[[/cell]][[/row]]\n[[/table]]\n[[/a]] z[[/a]]"
            ),
            "<p><a href=\"/start\"></a><a href=\"/start\"></a></p><table>\n<tr>\n<td>x</td>\n</tr>\n</table>\nz"
        );
        assert_eq!(
            render_wikidot(
                "[[a href=\"/start\"]]\n[[a href=\"/start\"]][[table]]\n[[row]][[cell]]x[[/cell]][[/row]]\n[[/table]]\n[[/a]] y[[/a]]"
            ),
            "<p><a href=\"/start\"><br /></a> <a href=\"/start\"></a></p><table>\n<tr>\n<td>x</td>\n</tr>\n</table><p><a href=\"/start\"></a> y</p>"
        );
        assert_eq!(
            render_wikidot("[[a_ href=\"/1\"]]a [[a href=\"/2\"]]b[[/a]] c[[/a]]"),
            "<p><a href=\"/1\">a</a> <a href=\"/2\">b</a> c</p>"
        );
    }

    #[test]
    fn wikidot_scored_anchor_after_explicit_list_blank_line_and_nested_anchor() {
        assert_eq!(
            render_wikidot(
                "[[ol]]\n[[li]]a[[/li]]\n[[/ol]]\n[[a_ href=\"#k\"]]\n\ngamma\n\n[[a href=\"#y\"]]eta[[/a]]  \n\n[[/a]]"
            ),
            "<ol>\n<li>a</li>\n</ol><a href=\"#k\">gamma<br />\n<br /></a><p><a href=\"#y\">eta</a></p>"
        );
        assert_eq!(
            render_wikidot(
                "[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n[[a_ href=\"#k\"]]\n\ngamma\n\n[[a href=\"#y\"]]eta[[/a]]  \n\n[[/a]]"
            ),
            "<ul>\n<li>a</li>\n</ul><a href=\"#k\">gamma<br />\n<br /></a><p><a href=\"#y\">eta</a></p>"
        );
        assert_eq!(
            render_wikidot(
                "[[ol]]\n[[li]]a[[/li]]\n[[/ol]]\n[[a_ href=\"#k\"]]\ngamma\n[[a href=\"#y\"]]eta[[/a]]\n[[/a]]"
            ),
            "<ol>\n<li>a</li>\n</ol><a href=\"#k\">gamma<br /></a> <a href=\"#y\">eta</a>"
        );
        assert_eq!(
            render_wikidot(
                "[[a_ href=\"/start\"]]\n[[a_ href=\"/start\"]][[table]]\n[[row]][[cell]]x[[/cell]][[/row]]\n[[/table]]\n[[/a]] y[[/a]]"
            ),
            "<p><a href=\"/start\"></a><a href=\"/start\"></a></p><table>\n<tr>\n<td>x</td>\n</tr>\n</table>\ny"
        );
    }

    #[test]
    fn wikidot_refcorr41_heading_anchor_cross_lines_and_list_close() {
        assert_eq!(
            render_wikidot(
                "+ [[a href=\"/target\" style=\"display: contents\"]]one\n+ two[[/a]]"
            ),
            "<h1 id=\"toc0\"><span><a style=\"display: contents\" href=\"/target\">one</a></span></h1><h1 id=\"toc1\"><span><span>two</span></span></h1>"
        );
        assert_eq!(
            render_wikidot("+ [[a href=\"/target\"]]one\n+ two\n+ three[[/a]]"),
            "<h1 id=\"toc0\"><span><a href=\"/target\">one</a></span></h1><h1 id=\"toc1\"><span><span>two</span></span></h1><h1 id=\"toc2\"><span>three</span></h1>"
        );
        assert_eq!(
            render_wikidot(
                "* [[a href=\"/target\" style=\"display: contents\"]]\n+ [[/a]]"
            ),
            "<ul>\n<li><a style=\"display: contents\" href=\"/target\"></a></li>\n</ul><h1 id=\"toc0\"><a style=\"display: contents\" href=\"/target\"></a></h1>"
        );
        assert_eq!(
            render_wikidot(
                "[[a href=\"/target\" style=\"display: contents\"]]\n+ heading\n[[/a]]"
            ),
            "<p><a style=\"display: contents\" href=\"/target\"></a></p><h1 id=\"toc0\"><a style=\"display: contents\" href=\"/target\"><span>heading</span></a></h1><p><a style=\"display: contents\" href=\"/target\"></a></p>"
        );
    }

    #[test]
    fn wikidot_refcorr54_unscored_anchor_with_scored_span_starts_new_paragraph() {
        assert_eq!(
            render_wikidot(
                "shape A2-anchor-at-root\n\n[[a href=\"https://example.com/x\" style=\"color: white;\"]]\n[[span_ style=\"display: inline-block; width: 100%;\"]]\nanchor body\n[[/span]]\n[[/a]]"
            ),
            "<p>shape A2-anchor-at-root</p><p><a style=\"color: white;\" href=\"https://example.com/x\"><span style=\"display: inline-block; width: 100%;\">anchor body</span></a></p>"
        );
        assert_eq!(
            render_wikidot(
                "shape A4-anchor-after-paragraph\n\nplain paragraph\n\n[[a href=\"https://example.com/x\" style=\"color: white;\"]]\n[[span_ style=\"display: inline-block; width: 100%;\"]]\nanchor body\n[[/span]]\n[[/a]]"
            ),
            "<p>shape A4-anchor-after-paragraph</p><p>plain paragraph</p><p><a style=\"color: white;\" href=\"https://example.com/x\"><span style=\"display: inline-block; width: 100%;\">anchor body</span></a></p>"
        );
        assert_eq!(
            render_wikidot("[[a href=\"x\"]]p1\n\n[[span_]]body[[/span]][[/a]]"),
            "<p><a href=\"x\">p1<span>body</span></a></p>"
        );
    }

    #[test]
    fn wikidot_refcorr61_and_64_anchor_crossing_opaque_embed_and_modules() {
        assert_eq!(
            render_wikidot(
                "[[a href=\"/target\" style=\"display: contents\"]]\n[[embed]]body[[/embed]]\n[[/a]]"
            ),
            "<p><a style=\"display: contents\" href=\"/target\"><br /></a></p>\n<div class=\"error-block\">Sorry, no match for the embedded content.</div><br />\n"
        );
        assert_eq!(
            render_wikidot(
                "[[a href=\"/target\"]]A6-before\n[[embed]]body[[/embed]]\nA6-after[[/a]]"
            ),
            "<p><a href=\"/target\">A6-before<br /></a></p>\n<div class=\"error-block\">Sorry, no match for the embedded content.</div><br />\nA6-after"
        );
        assert_eq!(
            render_wikidot(
                "[[a href=\"/target\"]]M3-before\n[[module NoSuchModule]]\nM3-after[[/a]]"
            ),
            "<p><a href=\"/target\">M3-before</a></p>\n<div class=\"error-block\"><a href=\"/target\">[[module <em>NoSuchModule</em>]] No such module, please</a><a href=\"/target\"></a> <a href=\"https://www.wikidot.com/doc:modules\" target=\"_blank\">check available modules</a> and fix this page.</div><p>M3-after</p>"
        );
        assert_eq!(
            render_wikidot(
                "[[a href=\"/target\"]]\n[[module NoSuchModule]]\n[[module NoSuchModule]]\n[[/a]]"
            ),
            "<p><a href=\"/target\"></a></p>\n<div class=\"error-block\"><a href=\"/target\">[[module <em>NoSuchModule</em>]] No such module, please</a><a href=\"/target\"></a> <a href=\"https://www.wikidot.com/doc:modules\" target=\"_blank\">check available modules</a> and fix this page.</div><div class=\"error-block\">[[module <em>NoSuchModule</em>]] No such module, please <a href=\"https://www.wikidot.com/doc:modules\" target=\"_blank\">check available modules</a> and fix this page.</div>"
        );
        assert_eq!(
            render_wikidot(
                "[[a href=\"/target\"]]before\n[[module css]]\n.probe { color: red; }\n[[/module]]\nafter[[/a]]"
            ),
            "<p><a href=\"/target\">before</a></p><p>after</p>"
        );
    }

    #[test]
    fn wikidot_refcorr74_empty_anchor_multiplicity_and_bold_anchor_open() {
        assert_eq!(
            render_wikidot("[[a]]\n[[a]]\n[[/a]]\n[[/a]]"),
            "<p><a href=\"\"></a><a href=\"\"></a></p>"
        );
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let page_info = PageInfo::dummy();
        let mut source = "[[a]]\n[[a]]\n[[/a]]\n[[/a]]\n[[/a]]".to_owned();
        crate::preprocess(&mut source);
        let tokens = crate::tokenize(&source);
        let parsed = crate::parse(&tokens, &page_info, &settings);
        let surplus_html = crate::render::Render::render(
            &crate::render::html::HtmlRender,
            parsed.value(),
            &page_info,
            &settings,
        )
        .body;
        assert_eq!(surplus_html, "<p><a href=\"\"></a><a href=\"\"></a></p>");
        assert_eq!(
            render_wikidot("[[a href=\"/1\"]]\n[[a href=\"/2\"]]\n[[/a]]\n[[/a]]"),
            "<p><a href=\"/1\"><br /></a> <a href=\"/2\"><br /></a><br /></p>"
        );
        assert_eq!(
            render_wikidot("**[[a]]**z[[/a]]"),
            "<p><a href=\"\">z</a></p>"
        );
        assert_eq!(
            render_wikidot("**[[a href=\"/x\"]]**z[[/a]]"),
            "<p><strong><a href=\"/x\">z</a></strong></p>"
        );
        assert_eq!(
            render_wikidot("//[[a]]//z[[/a]]"),
            "<p><em><a href=\"\">z</a></em></p>"
        );
    }

    #[test]
    fn wikidot_refcorr43_to_55_loose_scope_framing() {
        const R: &str = "<div style=\"text-align: right;\">";
        const C: &str = "<div style=\"text-align: center;\">";
        const PC: &str = "<p style=\"text-align: center;\">";
        const S85: &str = "<span style=\"font-size:85%;\">";
        const S110: &str = "<span style=\"font-size:110%;\">";
        const S150: &str = "<span style=\"font-size:150%;\">";
        const F: &str = "<span class=\"frag\">";
        const N: &str = "<span class=\"noto\">";
        const P: &str = "<span class=\"probe\">";
        const RED: &str = "<span style=\"color:red\">";
        const COLL: &str = "<div class=\"collapsible-block\">";
        const CO: &str = "[[collapsible show=\"+open\" hide=\"close\"]]";
        const DIVX: &str = "[[div]]\nx\n[[/div]]";
        const BR2: &str = "<br />\n<br />";
        let sp = |a: &str| format!("[[span {a}]]");
        let (sf, sn, spr) = (
            sp("class=\"frag\""),
            sp("class=\"noto\""),
            sp("class=\"probe\""),
        );
        let pre = |src: String, want: &str| {
            let out = render_wikidot(&src);
            assert!(out.starts_with(want), "unexpected: {out}");
        };
        let eq = |src: &str, want: &str| {
            assert_eq!(render_wikidot(src), want, "input: {src:?}")
        };

        pre(
            format!(
                "[[>]]\n[[/>]]\n[[size 85%]]\n{CO}\n\n> quote one\n> quote two\n[[/collapsible]]\n[[/size]]"
            ),
            &format!("{R}</div><br />\n{S85}{BR2}</span>{COLL}"),
        );
        pre(
            format!(
                "[[>]]\n[[/>]]\nplain closed\n[[size 85%]]\n{CO}\n\n> quote one\n[[/collapsible]]\n[[/size]]"
            ),
            &format!("{R}</div><br />\nplain closed<br />\n{S85}{BR2}</span>{COLL}"),
        );
        pre(
            format!("[[>]]\n[[/>]]\n[[size 85%]]{CO}\n> q\n[[/collapsible]]\n[[/size]]"),
            &format!("{R}</div><br />\n{COLL}"),
        );
        pre(
            format!(
                "[[>]]\n[[/>]]\n\n[[size 85%]]\n{CO}\n> q\n[[/collapsible]]\n[[/size]]"
            ),
            &format!("{R}</div>{COLL}"),
        );
        let w1c = render_wikidot(&format!(
            "[[=]]\n[[/=]]\n[[span style=\"padding: 10%;\"]]\n[[size 85%]]closed[[/size]]\n[[/span]]\n[[size 85%]]\n{CO}\n> quote one\n[[/collapsible]]\n[[/size]]"
        ));
        assert!(
            w1c.contains(&format!("</span><br />\n{S85}{BR2}</span>{COLL}")),
            "unexpected w1c: {w1c}"
        );

        eq(
            &format!("[[=]]\nx\n[[/=]]\n{sf}\n\nTEXT\nMORE[[/span]]"),
            &format!(
                "{C}<p>x</p></div><br />\n{F}{BR2}</span><p>{F}TEXT<br />\nMORE</span></p>"
            ),
        );
        eq(
            &format!("[[=]]\nx\n[[/=]]\n{sf}\n\n**TEXT**\n\nMORE[[/span]]"),
            &format!(
                "{C}<p>x</p></div><br />\n{F}{BR2}</span><p>{F}<strong>TEXT</strong></span></p><p>{F}MORE</span></p>"
            ),
        );
        eq(
            &format!("[[=]]\nx\n[[/=]]\n{sf}\n\n= TEXT\n\n= MORE[[/span]]"),
            &format!(
                "{C}<p>x</p></div><br />\n{F}{BR2}</span>{PC}{F}TEXT</span></p>{PC}{F}MORE</span></p>"
            ),
        );
        eq(
            "[[=]]\n.\n[[/=]]\n[[size 140%]]\n= //ring//\n[[/size]]",
            &format!(
                "{C}<p>.</p></div><br />\n<span style=\"font-size:140%;\">{BR2}</span>{PC}<span style=\"font-size:140%;\"><em>ring</em></span></p>"
            ),
        );
        eq(
            "[[div class=\"box\"]]\n[[=]]\n[[span class=\"title\"]]\nHEAD\n[[/span]]\n[[/=]]\n[[span class=\"body\"]]\n\nfirst\n\nsecond\n[[/span]]\n[[/div]]",
            &format!(
                "<div class=\"box\">{C}<p><span class=\"title\"><br />\nHEAD<br /></span></p></div><br />\n<span class=\"body\">{BR2}</span><p><span class=\"body\">first</span></p><p><span class=\"body\">second<br /></span></p></div>"
            ),
        );
        eq(
            &format!(
                "[[>]]\nx\n[[/>]]\n{sn}\nline1\n----\nline2\n----\nline3\n[[/span]]"
            ),
            &format!(
                "{R}<p>x</p></div><br />\n{N}<br />\nline1{BR2}</span><hr><p>{N}line2</span></p><hr><p>{N}line3<br /></span></p>"
            ),
        );
        eq(
            &format!("{DIVX}\n{sn}\nline1\n----\nline2\n[[/span]]"),
            &format!(
                "<div><p>x</p></div><br />\n{N}<br />\nline1</span><hr><p>{N}line2<br /></span></p>"
            ),
        );
        eq(
            "[[>]]\nX\n[[/>]]\n[[size 110%]]one\n\ntwo\n\nthree[[/size]]",
            &format!(
                "{R}<p>X</p></div><br />\n{S110}one{BR2}</span><p>{S110}two</span></p><p>{S110}three</span></p>"
            ),
        );
        eq(
            &format!("[[>]]\nX\n[[/>]]\n{sf}one\n\ntwo\n\nthree[[/span]]"),
            &format!(
                "{R}<p>X</p></div><br />\n{F}one{BR2}</span><p>{F}two</span></p><p>{F}three</span></p>"
            ),
        );
        eq(
            "[[>]]\nX\n[[/>]]\n[[a name=\"frag\"]]one\n\ntwo\n\nthree[[/a]]",
            &format!(
                "{R}<p>X</p></div><br />\n<a href=\"\">one{BR2}</a><p>two</p><p>three</p>"
            ),
        );
        eq(
            "[[>]]\nX\n[[/>]]\n[[size 110%]]\none\n\ntwo[[/size]]",
            &format!(
                "{R}<p>X</p></div><br />\n{S110}<br />\none{BR2}</span><p>{S110}two</span></p>"
            ),
        );
        eq(
            "[[size 110%]]one\n\ntwo\n\nthree[[/size]]",
            &format!(
                "<p>{S110}one</span></p><p>{S110}two</span></p><p>{S110}three</span></p>"
            ),
        );
        eq(
            "[[>]]\nX\n[[/>]]\n[[size 110%]]b-one\n\nb-two\n[[=]]\nb-center\n[[/=]]\nb-three\n\nb-four[[/size]]",
            &format!(
                "{R}<p>X</p></div><br />\n{S110}b-one{BR2}</span><p>{S110}b-two<br /></span></p>{C}{S110}{BR2}</span><p>{S110}b-center</span></p></div>{S110}<br />\nb-three{BR2}</span><p>{S110}b-four</span></p>"
            ),
        );
        eq(
            &format!("{spr}\n[[=]]\nf-center\n[[/=]]\n\nf-after\n\nf-next[[/span]]"),
            &format!(
                "<p>{P}<br /></span></p>{C}{P}{BR2}</span><p>{P}f-center</span></p></div><p>{P}f-after</span></p><p>{P}f-next</span></p>"
            ),
        );
        eq(
            &format!("{DIVX}\n{spr}j-one\n\nj-two[[/span]]"),
            &format!("<div><p>x</p></div><br />\n{P}j-one</span><p>{P}j-two</span></p>"),
        );
        eq(
            "[[span style=\"color:red\"]]\n[[<]]\nleft\n[[/<]]\nafter\n\nnext[[/span]]",
            &format!(
                "<p>{RED}<br /></span></p><div style=\"text-align: left;\">{RED}{BR2}</span><p>{RED}left</span></p></div>{RED}<br />\nafter</span><p>{RED}next</span></p>"
            ),
        );
        eq(
            "[[>]]\npub\n[[/>]]\n[[size 200%]]head[[/size]]\n[[size 150%]]first\n\nsecond\n[[/size]]",
            &format!(
                "{R}<p>pub</p></div><br />\n<span style=\"font-size:200%;\">head</span><br />\n{S150}first{BR2}</span><p>{S150}second<br /></span></p>"
            ),
        );
        eq(
            "[[>]]\npub\n[[/>]]\n@@@@\n[[size 150%]]first\n\nsecond\n[[/size]]",
            &format!(
                "{R}<p>pub</p></div><br />\n<br />\n{S150}first{BR2}</span><p>{S150}second<br /></span></p>"
            ),
        );
        eq(
            "[[>]]\npub\n[[/>]]\n[[size 150%]]before\n[[=]]\nfirst\n[[/=]]\nmiddle\n\n[[=]]\nsecond\n[[/=]]\n[[/size]]",
            &format!(
                "{R}<p>pub</p></div><br />\n{S150}before<br /></span>{C}{S150}{BR2}</span><p>{S150}first</span></p></div>{S150}<br />\nmiddle{BR2}</span>{C}{S150}{BR2}</span><p>{S150}second</span></p></div>{S150}<br /></span>"
            ),
        );
    }

    #[test]
    fn wikidot_refcorr181_scored_anchor_blockquote_and_plain_span_before_scored_span() {
        const A: &str = "<a href=\"https://example.com/scored\">";
        const SA: &str = "[[a_ href=\"https://example.com/scored\"]]";
        for (src, want) in [
            (
                format!("{SA}\n> quote line 1\n[[/a]]"),
                format!("{A}</a><blockquote><p>quote line 1</p></blockquote>"),
            ),
            (
                format!("{SA}\n> quote line 1\n> quote line 2\n[[/a]]"),
                format!("{A}</a><blockquote><p>quote line 1<br />\nquote line 2</p></blockquote>"),
            ),
            (
                format!("{SA}\n> outer\n>> inner\n[[/a]]"),
                format!("{A}</a><blockquote><p>outer</p><blockquote><p>inner</p></blockquote></blockquote>"),
            ),
            (
                format!("{SA}\nlead\n> quote line 1\n[[/a]]"),
                format!("<p>{A}lead</a></p><blockquote>{A}</a><p>quote line 1</p></blockquote>"),
            ),
            (
                format!("{SA}\n> quote line 1\ntail\n[[/a]]"),
                format!("{A}</a><blockquote><p>quote line 1</p></blockquote>\ntail"),
            ),
            (
                format!("{SA}\n> quote line 1\n[[/a]]\n\nafter"),
                format!("{A}</a><blockquote><p>quote line 1</p></blockquote>\nafter"),
            ),
            (
                format!("{SA}\nplain line 1\n[[/a]]"),
                format!("{A}plain line 1</a>"),
            ),
            (
                "[[span class=\"a\"]]p1[[/span]]\n\n[[span_ class=\"b\"]]p2[[/span]]".into(),
                "<p><span class=\"a\">p1</span></p><span class=\"b\">p2</span>".into(),
            ),
            (
                "[[span class=\"a\"]]p1\n\np2[[/span]]\n\n[[span_ class=\"b\"]]p3[[/span]]".into(),
                "<p><span class=\"a\">p1</span></p><p><span class=\"a\">p2</span></p><span class=\"b\">p3</span>".into(),
            ),
            (
                "[[span class=\"a\"]]p1[[/span]]\n[[span_ class=\"b\"]]p2[[/span]]".into(),
                "<span class=\"a\">p1</span><br />\n<span class=\"b\">p2</span>".into(),
            ),
            (
                "lead [[span class=\"a\"]]p1[[/span]]\n\n[[span_ class=\"b\"]]p2[[/span]]".into(),
                "<p>lead <span class=\"a\">p1</span></p><span class=\"b\">p2</span>".into(),
            ),
            (
                "first\n\n[[span_ class=\"s\"]]second[[/span]]".into(),
                "first<span class=\"s\">second</span>".into(),
            ),
            (
                "[[span class=\"a\"]]p1[[/span]] tail\n\n[[span_ class=\"b\"]]p2[[/span]]".into(),
                "<span class=\"a\">p1</span> tail<span class=\"b\">p2</span>".into(),
            ),
            (
                "[[span_ class=\"a\"]]p1[[/span]]\n\n[[span_ class=\"b\"]]p2[[/span]]".into(),
                "<span class=\"a\">p1</span><span class=\"b\">p2</span>".into(),
            ),
            (
                "[[a href=\"https://example.com\"]]p1[[/a]]\n\n[[span_ class=\"b\"]]p2[[/span]]".into(),
                "<a href=\"https://example.com\">p1</a><span class=\"b\">p2</span>".into(),
            ),
        ] {
            assert_eq!(render_wikidot(&src), want, "input: {src:?}");
        }
    }

    #[test]
    fn wikidot_refcorr102_divalign_math_and_refcorr47_heading_span_parity() {
        const C: &str = "<div style=\"text-align: center;\">";
        const S120: &str = "<span style=\"font-size:120%;\">";
        for (src, want) in [
            (
                "[[div]]\n[[span]]x\n[[/div]]\n\n[[=]]\nA\n[[/=]]\n\n[[=]]\n> B\n[[/=]]\n\n[[/span]]",
                format!(
                    "<div><p><span>x</span></p></div>{C}<p><span>A</span></p></div>{C}<blockquote><p><span>B</span></p></blockquote></div>"
                ),
            ),
            (
                "[[collapsible show=\"s\" hide=\"h\"]]\n[[size 120%]]x\n[[/collapsible]]\n\n[[=]]\nA\n[[/=]]\n\n[[=]]\n> B\n[[/=]]\n\n[[/size]]",
                format!(
                    "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">s</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">h</a></div><div class=\"collapsible-block-content\"><p>{S120}x</span></p></div></div></div>{C}<p>{S120}A</span></p></div>{C}<blockquote><p>{S120}B</span></p></blockquote></div>"
                ),
            ),
            (
                "[[div]]\n[[=]]\n[[span]]A\n[[/=]]\n[[/div]]\n\n[[=]]\n> B\n[[/=]]\n\n[[/span]]",
                format!(
                    "<div>{C}<p><span>A</span></p></div></div>{C}<blockquote><p><span>B</span></p></blockquote></div>"
                ),
            ),
            (
                "[[=]]\n[[size 85%]]\nlead\n[[/=]]\n* item\n[[=]]\nmid\n[[/=]]\n[[/size]]",
                format!(
                    "{C}<p><span style=\"font-size:85%;\"><br />\nlead</span></p></div><ul>\n<li><span style=\"font-size:85%;\">item</span></li>\n</ul>{C}<span style=\"font-size:85%;\"><br />\n<br /></span><p><span style=\"font-size:85%;\">mid</span></p></div><span style=\"font-size:85%;\"><br /></span>"
                ),
            ),
            (
                "**[[ul]]\n[[li]]\na\n\n[[math]]\nm\n[[/math]]\n[[/li]]\n[[/ul]]**",
                "**<ul>\n<li>a<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} m \\end{equation}</div></li>\n</ul>\n**".into(),
            ),
        ] {
            assert_eq!(render_wikidot(src), want, "input: {src:?}");
        }

        let heading_chain = render_wikidot(
            "P1\n\n+ [[collapsible]][[/collapsible]]\n\nP2\n\n+ [[collapsible]]x[[/collapsible]]\n\nP3",
        );
        assert!(
            heading_chain.contains("<p><span>P2</span></p>"),
            "{heading_chain}"
        );
        assert!(heading_chain.ends_with("<p>P3</p>"), "{heading_chain}");

        let centered_under_span = render_wikidot(
            "+ [[collapsible]][[/collapsible]]\n\n= [[collapsible]]\nline1\n[[/collapsible]]",
        );
        assert!(
            centered_under_span.contains(
                "<div class=\"collapsible-block-content\"><span><br />\n<br /></span><p><span>line1</span></p></div>"
            ),
            "{centered_under_span}",
        );

        let bottom_hide = render_wikidot(
            "+ [[collapsible hideLocation=\"bottom\"]]x[[/collapsible]]\n\nP10\n\n= [[collapsible hideLocation=\"both\"]]x[[/collapsible]]",
        );
        assert!(
            bottom_hide.contains(
                "<p>P10</p><p style=\"text-align: center;\"></p><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">"
            ),
            "{bottom_hide}",
        );
    }

    #[test]
    fn wikidot_refcorr191_scored_anchor_before_code() {
        const A: &str = "<a href=\"http://example.com\"></a>";
        const ADC: &str =
            "<a style=\"display: contents\" href=\"http://example.com\"></a>";
        const CODE: &str = "<div class=\"code\">\n<pre><code>x</code></pre></div>";
        const CODE_A: &str = "<div class=\"code\">\n<a href=\"http://example.com\"></a><pre><code>x</code></pre></div>";
        const COL_HEAD: &str = "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">W</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></div><div class=\"collapsible-block-content\">";
        const COL_TAIL: &str = "</div></div></div>";
        for (id, input, want) in [
            (
                "i426-min-06-root-scored-a-code",
                "[[a_ href=\"http://example.com\"]]\n[[code]]\nx\n[[/code]]\n[[/a]]",
                format!("{A}{CODE}"),
            ),
            (
                "i426-min-07-collapsible-scored-a-code",
                "[[collapsible show=\"W\" hide=\"H\"]]\n[[a_ href=\"http://example.com\"]]\n[[code]]\nx\n[[/code]]\n[[/a]]\n[[/collapsible]]",
                format!("{COL_HEAD}{A}{CODE}{COL_TAIL}"),
            ),
            (
                "i426-var-01-scored-a-display-contents-code",
                "[[a_ href=\"http://example.com\" style=\"display: contents\"]]\n[[code]]\nx\n[[/code]]\n[[/a]]",
                format!("{ADC}{CODE}"),
            ),
            (
                "i426-var-02-scored-a-code-trailing-text",
                "[[a_ href=\"http://example.com\"]]\n[[code]]\nx\n[[/code]]\nafter[[/a]]",
                format!("{A}{CODE}<br />\nafter"),
            ),
            (
                "i426-var-03-scored-a-blank-line-code",
                "[[a_ href=\"http://example.com\"]]\n\n[[code]]\nx\n[[/code]]\n[[/a]]",
                format!("{A}{CODE}"),
            ),
            (
                "i426-var-04-scored-a-after-different-link-para",
                "[[a href=\"http://other.com\"]]prev[[/a]]\n\n[[a_ href=\"http://example.com\"]]\n[[code]]\nx\n[[/code]]\n[[/a]]",
                format!("<p><a href=\"http://other.com\">prev</a></p>{A}{CODE}"),
            ),
            (
                "i426-ctrl-01-scored-a-before-and-after-text",
                "[[a_ href=\"http://example.com\"]]before\n[[code]]\nx\n[[/code]]\nafter[[/a]]",
                format!(
                    "<p><a href=\"http://example.com\">before</a></p>{CODE_A}<br />\nafter"
                ),
            ),
            (
                "i426-ctrl-02-unscored-a-root-code",
                "[[a href=\"http://example.com\"]]\n[[code]]\nx\n[[/code]]\n[[/a]]",
                format!("<p>{A}</p>{CODE_A}<br />\n"),
            ),
            (
                "i426-ctrl-03-unscored-a-collapsible-code",
                "[[collapsible show=\"W\" hide=\"H\"]]\n[[a href=\"http://example.com\"]]\n[[code]]\nx\n[[/code]]\n[[/a]]\n[[/collapsible]]",
                format!("{COL_HEAD}<p>{A}</p>{CODE_A}<br />\n{COL_TAIL}"),
            ),
        ] {
            assert_eq!(render_wikidot(input), want, "case: {id}");
        }
    }

    #[test]
    fn wikidot_refcorr227_parity() {
        const S110: &str = "<span style=\"font-size:110%;\">";
        const S120: &str = "<span style=\"font-size:120%;\">";
        const S80: &str = "<span style=\"font-size:80%;\">";
        const BR2: &str = "<br />\n<br />";
        const COL_110: &str = "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><span style=\"font-size:110%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;show&nbsp;block</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><span style=\"font-size:110%;\"><a class=\"collapsible-block-link\" href=\"javascript:;\">\u{2013}&nbsp;hide&nbsp;block</a></span></div><div class=\"collapsible-block-content\">";
        const COL_END: &str = "</div></div></div>";

        for (id, input, want) in [
            (
                "rc227_01_size_para_divalign",
                "[[size 120%]]\nPara\n\n[[=]]\nAligned\n[[/=]]\n[[/size]]",
                format!(
                    "<p>{S120}<br />\nPara</span></p><div style=\"text-align: center;\">{S120}{BR2}</span><p>{S120}Aligned</span></p></div>{S120}<br /></span>"
                ),
            ),
            (
                "rc227_02_size_bq_divalign",
                "[[size 120%]]\n> Q\n\n[[=]]\nAligned\n[[/=]]\n[[/size]]",
                format!(
                    "<blockquote><p>{S120}Q</span></p></blockquote><div style=\"text-align: center;\">{S120}{BR2}</span><p>{S120}Aligned</span></p></div>{S120}<br /></span>"
                ),
            ),
            (
                "rc227_03_size_deflist_divalign_right",
                "[[size 120%]]\n: T : D\n\n[[>]]\nRight\n[[/>]]\n[[/size]]",
                format!(
                    "{S120}<br /></span><dl>\n<dt>{S120}T</span></dt>\n<dd>{S120}D</span></dd>\n</dl>\n<div style=\"text-align: right;\">{S120}{BR2}</span><p>{S120}Right</span></p></div>{S120}<br /></span>"
                ),
            ),
            (
                "rc227_05_size_para_divalign_after",
                "[[size 120%]]\nBefore\n\n[[==]]\nJustified\n[[/==]]\n\nAfter\n[[/size]]",
                format!(
                    "<p>{S120}<br />\nBefore</span></p><div style=\"text-align: justify;\">{S120}{BR2}</span><p>{S120}Justified</span></p></div><p>{S120}After<br /></span></p>"
                ),
            ),
            (
                "rc227_06_size_nested_divalign",
                "[[size 120%]][[size 80%]]\nPara\n\n[[<]]\nLeft\n[[/<]]\n[[/size]][[/size]]",
                format!(
                    "<p>{S120}{S80}<br />\nPara</span></span></p><div style=\"text-align: left;\">{S120}{BR2}</span><p>{S120}Left</span></p></div>{S120}<br /></span>"
                ),
            ),
            (
                "rc227_07_ctrl_size_first_divalign",
                "[[size 120%]]\n[[=]]\nFirstOnly\n[[/=]]\n[[/size]]",
                format!(
                    "<p>{S120}<br /></span></p><div style=\"text-align: center;\">{S120}{BR2}</span><p>{S120}FirstOnly</span></p></div>{S120}<br /></span>"
                ),
            ),
            (
                "rc227_08_size_col_deflist",
                "[[size 110%]][[collapsible]]\n: Term : Def\n[[/collapsible]][[/size]]",
                format!(
                    "{COL_110}<dl>\n<dt>{S110}Term</span></dt>\n<dd>{S110}Def</span></dd>\n</dl>\n{COL_END}"
                ),
            ),
            (
                "rc227_09_size_col_ul",
                "[[size 110%]][[collapsible]]\n* bullet\n[[/collapsible]][[/size]]",
                format!("{COL_110}<ul>\n<li>{S110}bullet</span></li>\n</ul>{COL_END}"),
            ),
            (
                "rc227_10_size_col_ol",
                "[[size 110%]][[collapsible]]\n# numbered\n[[/collapsible]][[/size]]",
                format!("{COL_110}<ol>\n<li>{S110}numbered</span></li>\n</ol>{COL_END}"),
            ),
            (
                "rc227_11_size_col_table",
                "[[size 110%]][[collapsible]]\n|| a || b ||\n[[/collapsible]][[/size]]",
                format!(
                    "{COL_110}<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>{COL_END}"
                ),
            ),
            (
                "rc227_12_size_col_center",
                "[[size 110%]][[collapsible]]\n= centered\n[[/collapsible]][[/size]]",
                format!(
                    "{COL_110}<p style=\"text-align: center;\">{S110}centered</span></p>{COL_END}"
                ),
            ),
            (
                "rc227_13_size_col_deflist_bq",
                "> [[size 110%]][[collapsible show=\"+ S\" hide=\"- H\"]]\n> : Term : Val\n> [[/collapsible]][[/size]]",
                format!(
                    "<blockquote><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\">{S110}<a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;S</a></span></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\">{S110}<a class=\"collapsible-block-link\" href=\"javascript:;\">-&nbsp;H</a></span></div><div class=\"collapsible-block-content\"><dl>\n<dt>{S110}Term</span></dt>\n<dd>{S110}Val</span></dd>\n</dl>\n{COL_END}</blockquote>"
                ),
            ),
            (
                "rc227_14_ctrl_size_col_plain",
                "[[size 110%]][[collapsible]]\nPlain single line\n[[/collapsible]][[/size]]",
                format!("{COL_110}<p>{S110}Plain single line</span></p>{COL_END}"),
            ),
        ] {
            assert_eq!(render_wikidot(input), want, "case: {id}");
        }

        let tabview = render_wikidot(
            "[[size 130%]]\n[[tabview]]\n[[tab A]]\n[[=]]\nInTab\n[[/=]]\n[[/tab]]\n[[/tabview]]\n[[/size]]",
        );
        assert!(
            tabview.contains(
                "<div style=\"text-align: center;\"><span style=\"font-size:130%;\"><br />\n<br /></span><p><span style=\"font-size:130%;\">InTab</span></p></div>"
            ),
            "case: rc227_04_size_tabview_divalign: {tabview}"
        );
    }

    #[test]
    fn wikidot_refcorr230_parity() {
        const IMG_A: &str =
            "<img src=\"https://example.com/a.png\" alt=\"a.png\" class=\"image\">";
        const IMG_B: &str =
            "<img src=\"https://example.com/b.png\" alt=\"b.png\" class=\"image\">";
        const S120: &str = "<span style=\"font-size:120%;\">";
        const SN: &str = "<span style=\"color:navy\">";
        const SB: &str = "<span class=\"box\">";
        const S1: &str = "<span id=\"u-s1\">";
        const ST: &str = "<span style=\"color:teal\">";

        for (id, input, want) in [
            (
                "rc230_01_deflist_fright_img_end",
                ": T : [[f>image https://example.com/a.png]] end",
                format!(
                    "<dl>\n<dt>T</dt>\n<dd><div class=\"image-container floatright\">{IMG_A}</div>end</dd>\n</dl>\n"
                ),
            ),
            (
                "rc230_02_deflist_fleft_img_end",
                ": T : [[f<image https://example.com/a.png]] end",
                format!(
                    "<dl>\n<dt>T</dt>\n<dd><div class=\"image-container floatleft\">{IMG_A}</div>end</dd>\n</dl>\n"
                ),
            ),
            (
                "rc230_03_deflist_center_img_end",
                ": T : [[=image https://example.com/a.png]] end",
                format!(
                    "<dl>\n<dt>T</dt>\n<dd><div class=\"image-container aligncenter\">{IMG_A}</div>end</dd>\n</dl>\n"
                ),
            ),
            (
                "rc230_04_deflist_pre_and_post_img",
                ": T : pre [[f>image https://example.com/a.png]] post",
                format!(
                    "<dl>\n<dt>T</dt>\n<dd>pre<div class=\"image-container floatright\">{IMG_A}</div>post</dd>\n</dl>\n"
                ),
            ),
            (
                "rc230_05_deflist_multi_items_img",
                ": T1 : [[f<image https://example.com/a.png]] mid\n: T2 : [[f>image https://example.com/b.png]] end",
                format!(
                    "<dl>\n<dt>T1</dt>\n<dd><div class=\"image-container floatleft\">{IMG_A}</div>mid</dd>\n<dt>T2</dt>\n<dd><div class=\"image-container floatright\">{IMG_B}</div>end</dd>\n</dl>\n"
                ),
            ),
            (
                "rc230_06_span_para_divalign",
                "[[span style=\"color:navy\"]]\nLead\n\n[[=]]\nAligned\n[[/=]]\n[[/span]]",
                format!(
                    "<p>{SN}<br />\nLead</span></p><div style=\"text-align: center;\">{SN}<br />\n<br /></span><p>{SN}Aligned</span></p></div>{SN}<br /></span>"
                ),
            ),
            (
                "rc230_07_span_bq_divalign_right",
                "[[span class=\"box\"]]\n> Q\n\n[[>]]\nRight\n[[/>]]\n[[/span]]",
                format!(
                    "<blockquote><p>{SB}Q</span></p></blockquote><div style=\"text-align: right;\">{SB}<br />\n<br /></span><p>{SB}Right</span></p></div>{SB}<br /></span>"
                ),
            ),
            (
                "rc230_08_span_deflist_divalign_justify",
                "[[span id=\"s1\"]]\n: T : D\n\n[[==]]\nJustified\n[[/==]]\n[[/span]]",
                format!(
                    "{S1}<br /></span><dl>\n<dt>{S1}T</span></dt>\n<dd>{S1}D</span></dd>\n</dl>\n<p>{S1}</span></p><div style=\"text-align: justify;\">{S1}<br />\n<br /></span><p>{S1}Justified</span></p><p>{S1}</span></p></div>{S1}<br /></span>"
                ),
            ),
            (
                "rc230_09_ctrl_span_first_divalign",
                "[[span style=\"color:navy\"]]\n[[=]]\nFirst\n[[/=]]\n[[/span]]",
                format!(
                    "<p>{SN}<br /></span></p><div style=\"text-align: center;\">{SN}<br />\n<br /></span><p>{SN}First</span></p></div>{SN}<br /></span>"
                ),
            ),
            (
                "rc230_10_size_consec_center_right",
                "[[size 120%]]\n[[=]]\nC1\n[[/=]]\n[[>]]\nR1\n[[/>]]\n[[/size]]",
                format!(
                    "<p>{S120}<br /></span></p><div style=\"text-align: center;\">{S120}<br />\n<br /></span><p>{S120}C1</span></p></div>{S120}<br /></span><div style=\"text-align: right;\">{S120}<br />\n<br /></span><p>{S120}R1</span></p></div>{S120}<br /></span>"
                ),
            ),
            (
                "rc230_11_size_consec_three_aligns",
                "[[size 120%]]\n[[=]]\nC1\n[[/=]]\n[[==]]\nJ1\n[[/==]]\n[[<]]\nL1\n[[/<]]\n[[/size]]",
                format!(
                    "<p>{S120}<br /></span></p><div style=\"text-align: center;\">{S120}<br />\n<br /></span><p>{S120}C1</span></p></div>{S120}<br /></span><div style=\"text-align: justify;\">{S120}<br />\n<br /></span><p>{S120}J1</span></p></div>{S120}<br /></span><div style=\"text-align: left;\">{S120}<br />\n<br /></span><p>{S120}L1</span></p></div>{S120}<br /></span>"
                ),
            ),
            (
                "rc230_12_size_consec_right_center",
                "[[size 120%]]\n[[>]]\nR1\n[[/>]]\n[[=]]\nC1\n[[/=]]\n[[/size]]",
                format!(
                    "<p>{S120}<br /></span></p><div style=\"text-align: right;\">{S120}<br />\n<br /></span><p>{S120}R1</span></p></div>{S120}<br /></span><div style=\"text-align: center;\">{S120}<br />\n<br /></span><p>{S120}C1</span></p></div>{S120}<br /></span>"
                ),
            ),
            (
                "rc230_13_size_consec_center_center",
                "[[size 120%]]\n[[=]]\nC1\n[[/=]]\n[[=]]\nC2\n[[/=]]\n[[/size]]",
                format!(
                    "<p>{S120}<br /></span></p><div style=\"text-align: center;\">{S120}<br />\n<br /></span><p>{S120}C1</span></p></div>{S120}<br /></span><div style=\"text-align: center;\">{S120}<br />\n<br /></span><p>{S120}C2</span></p></div>{S120}<br /></span>"
                ),
            ),
            (
                "rc230_14_span_consec_center_left",
                "[[span style=\"color:teal\"]]\n[[=]]\nC1\n[[/=]]\n[[<]]\nL1\n[[/<]]\n[[/span]]",
                format!(
                    "<p>{ST}<br /></span></p><div style=\"text-align: center;\">{ST}<br />\n<br /></span><p>{ST}C1</span></p></div>{ST}<br /></span><div style=\"text-align: left;\">{ST}<br />\n<br /></span><p>{ST}L1</span></p></div>{ST}<br /></span>"
                ),
            ),
        ] {
            assert_eq!(render_wikidot(input), want, "case: {id}");
        }
    }

    #[test]
    fn wikidot_refcorr232_parity() {
        const SA: &str = "<span id=\"u-a\">";
        const SACS: &str = "<span id=\"u-a\" class=\"c\" style=\"color:navy\">";
        const S120: &str = "<span style=\"font-size:120%;\">";
        const ST: &str = "<span style=\"color:teal\">";

        let div_id = |align: &str, s: &str, text: &str| {
            format!(
                "<div style=\"text-align: {align};\">{s}<br />\n<br /></span><p>{s}{text}</span></p><p>{s}</span></p></div>"
            )
        };
        let div_plain = |align: &str, s: &str, text: &str| {
            format!(
                "<div style=\"text-align: {align};\">{s}<br />\n<br /></span><p>{s}{text}</span></p></div>"
            )
        };

        for (id, input, want) in [
            (
                "refcorr232_01_witness_599",
                "[[span id=\"a\"]]\n[[=]]\nA\n[[/=]]\n[[>]]\nB\n[[/>]]\n[[/span]]",
                format!(
                    "<p>{SA}<br /></span></p>{}{SA}<br /></span>{}{SA}<br /></span>",
                    div_id("center", SA, "A"),
                    div_id("right", SA, "B"),
                ),
            ),
            (
                "refcorr232_02_span_id_three_align",
                "[[span id=\"a\"]]\n[[=]]\nA\n[[/=]]\n[[==]]\nB\n[[/==]]\n[[<]]\nC\n[[/<]]\n[[/span]]",
                format!(
                    "<p>{SA}<br /></span></p>{}{SA}<br /></span>{}{SA}<br /></span>{}{SA}<br /></span>",
                    div_id("center", SA, "A"),
                    div_id("justify", SA, "B"),
                    div_id("left", SA, "C"),
                ),
            ),
            (
                "refcorr232_03_span_id_right_then_center",
                "[[span id=\"a\"]]\n[[>]]\nA\n[[/>]]\n[[=]]\nB\n[[/=]]\n[[/span]]",
                format!(
                    "<p>{SA}<br /></span></p>{}{SA}<br /></span>{}{SA}<br /></span>",
                    div_id("right", SA, "A"),
                    div_id("center", SA, "B"),
                ),
            ),
            (
                "refcorr232_04_span_id_center_then_center",
                "[[span id=\"a\"]]\n[[=]]\nA\n[[/=]]\n[[=]]\nB\n[[/=]]\n[[/span]]",
                format!(
                    "<p>{SA}<br /></span></p>{}{SA}<br /></span>{}{SA}<br /></span>",
                    div_id("center", SA, "A"),
                    div_id("center", SA, "B"),
                ),
            ),
            (
                "refcorr232_05_span_id_class_style",
                "[[span id=\"a\" class=\"c\" style=\"color:navy\"]]\n[[=]]\nA\n[[/=]]\n[[>]]\nB\n[[/>]]\n[[/span]]",
                format!(
                    "<p>{SACS}<br /></span></p>{}{SACS}<br /></span>{}{SACS}<br /></span>",
                    div_id("center", SACS, "A"),
                    div_id("right", SACS, "B"),
                ),
            ),
            (
                "refcorr232_07_span_id_lead_para",
                "[[span id=\"a\"]]\nLead\n\n[[=]]\nA\n[[/=]]\n[[>]]\nB\n[[/>]]\n[[/span]]",
                format!(
                    "<p>{SA}<br />\nLead</span></p><p>{SA}</span></p>{}{SA}<br /></span>{}{SA}<br /></span>",
                    div_id("center", SA, "A"),
                    div_id("right", SA, "B"),
                ),
            ),
            (
                "refcorr232_08_span_id_tail_para",
                "[[span id=\"a\"]]\n[[=]]\nA\n[[/=]]\n[[>]]\nB\n[[/>]]\n\nTail\n[[/span]]",
                format!(
                    "<p>{SA}<br /></span></p>{}{SA}<br /></span>{}<p>{SA}Tail<br /></span></p>",
                    div_id("center", SA, "A"),
                    div_id("right", SA, "B"),
                ),
            ),
            (
                "refcorr232_09_size_wrapping_span_id",
                "[[size 120%]][[span id=\"a\"]]\n[[=]]\nA\n[[/=]]\n[[>]]\nB\n[[/>]]\n[[/span]][[/size]]",
                format!(
                    "<p>{S120}{SA}<br /></span></span></p>{}{S120}<br /></span>{}{S120}<br /></span>",
                    div_plain("center", S120, "A"),
                    div_plain("right", S120, "B"),
                ),
            ),
            (
                "refcorr232_10_span_id_blank_line_between",
                "[[span id=\"a\"]]\n[[=]]\nA\n[[/=]]\n\n[[>]]\nB\n[[/>]]\n[[/span]]",
                format!(
                    "<p>{SA}<br /></span></p>{}<p>{SA}</span></p>{}{SA}<br /></span>",
                    div_id("center", SA, "A"),
                    div_id("right", SA, "B"),
                ),
            ),
            (
                "refcorr232_11_control_size_consecutive",
                "[[size 120%]]\n[[=]]\nA\n[[/=]]\n[[>]]\nB\n[[/>]]\n[[/size]]",
                format!(
                    "<p>{S120}<br /></span></p>{}{S120}<br /></span>{}{S120}<br /></span>",
                    div_plain("center", S120, "A"),
                    div_plain("right", S120, "B"),
                ),
            ),
            (
                "refcorr232_12_control_span_style_only",
                "[[span style=\"color:teal\"]]\n[[=]]\nA\n[[/=]]\n[[>]]\nB\n[[/>]]\n[[/span]]",
                format!(
                    "<p>{ST}<br /></span></p>{}{ST}<br /></span>{}{ST}<br /></span>",
                    div_plain("center", ST, "A"),
                    div_plain("right", ST, "B"),
                ),
            ),
            (
                "refcorr232_13_control_no_span",
                "[[=]]\nA\n[[/=]]\n[[>]]\nB\n[[/>]]",
                "<div style=\"text-align: center;\"><p>A</p></div><br />\n<div style=\"text-align: right;\"><p>B</p></div>".to_owned(),
            ),
        ] {
            assert_eq!(render_wikidot(input), want, "case: {id}");
        }

        let render_lossy = |source: &str| {
            use crate::render::{Render, html::HtmlRender};
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut source = source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };
        assert_eq!(
            render_lossy(
                "[[span_ id=\"a\"]]\n[[=]]\nA\n[[/=]]\n[[>]]\nB\n[[/>]]\n[[/span]]"
            ),
            format!(
                "{SA}[[=]]<br />\nA<br />\n[[/=]]<br />\n[[&gt;]]<br />\nB<br />\n[[/&gt;]]</span>"
            ),
            "case: refcorr232_06_span_scored_id",
        );
    }

    #[test]
    fn wikidot_refcorr237_parity() {
        const SP: &str = "<span>";
        const S120: &str = "<span style=\"font-size:120%;\">";
        const SOUT: &str = "<span class=\"outer\" style=\"color:navy\">";
        const SID: &str = "<span id=\"u-s1\" class=\"c1\">";
        const S15: &str = "<span style=\"font-size:1.5em;\">";
        const S90: &str = "<span style=\"font-size:90%;\">";

        let nested = |s: &str, outer: &str, inner: &str, body: &str, tail: &str| {
            format!(
                "<p>{s}<br /></span></p><div style=\"text-align: {outer};\">{s}<br />\n<br /></span><div style=\"text-align: {inner};\">{s}<br />\n<br /></span><p>{s}{body}</span></p></div>{s}<br />\n{tail}<br />\n<br /></span></div>{s}<br /></span>"
            )
        };

        for (id, input, want) in [
            (
                "w100-s2-01",
                "[[span]]\n[[=]]\n[[<]]\nB\n[[/<]]\nC\n[[/=]]\n[[/span]]",
                nested(SP, "center", "left", "B", "C"),
            ),
            (
                "w100-s2-02",
                "[[size 120%]]\n[[=]]\n[[<]]\nB\n[[/<]]\nC\n[[/=]]\n[[/size]]",
                nested(S120, "center", "left", "B", "C"),
            ),
            (
                "w100-s2-03",
                "[[span class=\"outer\" style=\"color:navy\"]]\n[[=]]\nCenter top\n[[<]]\nLeft mid\n[[>]]\nRight inner\n[[/>]]\n[[/<]]\nCenter bottom\n[[/=]]\n[[/span]]",
                format!(
                    "<p>{SOUT}<br /></span></p><div style=\"text-align: center;\">{SOUT}<br />\n<br /></span><p>{SOUT}Center top<br /></span></p><div style=\"text-align: left;\">{SOUT}<br />\n<br /></span><p>{SOUT}Left mid<br /></span></p><div style=\"text-align: right;\">{SOUT}<br />\n<br /></span><p>{SOUT}Right inner</span></p></div></div>{SOUT}<br />\nCenter bottom<br />\n<br /></span></div>{SOUT}<br /></span>"
                ),
            ),
            (
                "w100-s2-04",
                "[[span id=\"s1\" class=\"c1\"]]\n[[>]]\n[[==]]\nInner justify\n[[/==]]\nTail right\n[[/>]]\n[[/span]]",
                format!(
                    "<p>{SID}<br /></span></p><div style=\"text-align: right;\">{SID}<br />\n<br /></span><p>{SID}</span></p><div style=\"text-align: justify;\">{SID}<br />\n<br /></span><p>{SID}Inner justify</span></p><p>{SID}</span></p></div>{SID}<br />\nTail right<br />\n<br /></span><p>{SID}</span></p></div>{SID}<br /></span>"
                ),
            ),
            (
                "w100-s2-05",
                "[[size 1.5em]]\n[[<]]\n[[=]]\nInner center\n[[/=]]\nAfter center\n[[/<]]\n[[/size]]",
                nested(S15, "left", "center", "Inner center", "After center"),
            ),
            (
                "w100-s2-06",
                "[[span]]\n[[=]]\n[[=]]\nInner center\n[[/=]]\nAfter inner center\n[[/=]]\n[[/span]]",
                nested(SP, "center", "center", "Inner center", "After inner center"),
            ),
            (
                "w100-s2-07",
                "[[span]]\n[[==]]\n[[>]]\nRight\n[[/>]]\nTail 1\nTail 2\n[[/==]]\n[[/span]]",
                nested(SP, "justify", "right", "Right", "Tail 1<br />\nTail 2"),
            ),
            (
                "w100-s2-08",
                "[[size 90%]]\n[[<]]\n[[>]]\n[[==]]\nDeep\n[[/==]]\nMid tail\n[[/>]]\nOuter tail\n[[/<]]\n[[/size]]",
                format!(
                    "<p>{S90}<br /></span></p><div style=\"text-align: left;\">{S90}<br />\n<br /></span><div style=\"text-align: right;\">{S90}<br />\n<br /></span><div style=\"text-align: justify;\">{S90}<br />\n<br /></span><p>{S90}Deep</span></p></div>{S90}<br />\nMid tail<br />\n<br /></span></div>{S90}<br />\nOuter tail<br />\n<br /></span></div>{S90}<br /></span>"
                ),
            ),
            (
                "w100-s2-09",
                "[[=]]\n[[<]]\nB\n[[/<]]\nC\n[[/=]]",
                "<div style=\"text-align: center;\"><div style=\"text-align: left;\"><p>B</p></div><br />\nC</div>".to_owned(),
            ),
            (
                "w100-s2-10",
                "[[span]]\n[[=]]\nB\n[[/=]]\n[[/span]]",
                format!(
                    "<p>{SP}<br /></span></p><div style=\"text-align: center;\">{SP}<br />\n<br /></span><p>{SP}B</span></p></div>{SP}<br /></span>"
                ),
            ),
            (
                "w100-s2-11",
                "[[span]]\n[[=]]\nA\n[[/=]]\n[[<]]\nB\n[[/<]]\n[[/span]]",
                format!(
                    "<p>{SP}<br /></span></p><div style=\"text-align: center;\">{SP}<br />\n<br /></span><p>{SP}A</span></p></div>{SP}<br /></span><div style=\"text-align: left;\">{SP}<br />\n<br /></span><p>{SP}B</span></p></div>{SP}<br /></span>"
                ),
            ),
        ] {
            assert_eq!(render_wikidot(input), want, "case: {id}");
        }

        let render_lossy = |source: &str| {
            use crate::render::{Render, html::HtmlRender};
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut source = source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };
        assert_eq!(
            render_lossy("[[span_]]\n[[=]]\n[[<]]\nB\n[[/<]]\nC\n[[/=]]\n[[/span]]"),
            format!(
                "<p>{SP}[[=]]<br /></span></p><div style=\"text-align: left;\">{SP}<br />\n<br /></span><p>{SP}B</span></p></div>{SP}<br />\nC<br />\n[[/=]]</span>"
            ),
            "case: w100-s2-12",
        );
    }

    #[test]
    fn wikidot_refcorr238_parity() {
        const SP: &str = "<span>";
        const S120: &str = "<span style=\"font-size:120%;\">";
        const SLNK: &str = "<span class=\"sp-lnk\">";

        let anchored = |s: &str, lead: &str, align: &str| {
            format!(
                "<p>{s}{lead}</span></p><div style=\"text-align: {align};\">{s}<br />\n<br /></span><p>{s}X</span></p></div>{s}<br /></span>"
            )
        };

        for (id, input, want) in [
            (
                "rc238-01",
                "[[span]]\n[[# a]]\n[[=]]\nX\n[[/=]]\n[[/span]]",
                anchored(SP, "<br />\n<a name=\"a\"></a><br />", "center"),
            ),
            (
                "rc238-02",
                "[[size 120%]]\n[[# a]]\n[[=]]\nX\n[[/=]]\n[[/size]]",
                anchored(S120, "<br />\n<a name=\"a\"></a><br />", "center"),
            ),
            (
                "rc238-03",
                "[[span class=\"sp-lnk\"]]\n[[# sp-anc]]\n[[=]]\n[https://example.com/1 Link One]\n[[/=]]\n[[>]]\n[[[page-two|Link Two]]]\n[[/>]]\n[[/span]]",
                format!(
                    "<p>{SLNK}<br />\n<a name=\"sp-anc\"></a><br /></span></p><div style=\"text-align: center;\">{SLNK}<br />\n<br /></span><p>{SLNK}<a href=\"https://example.com/1\">Link One</a></span></p></div>{SLNK}<br /></span><div style=\"text-align: right;\">{SLNK}<br />\n<br /></span><p>{SLNK}<a href=\"/page-two\">Link Two</a></span></p></div>{SLNK}<br /></span>"
                ),
            ),
            (
                "rc238-04",
                "[[span]]\n[[# a]]\n[[<]]\nX\n[[/<]]\n[[/span]]",
                anchored(SP, "<br />\n<a name=\"a\"></a><br />", "left"),
            ),
            (
                "rc238-05",
                "[[span]]\n[[# a]]\n[[>]]\nX\n[[/>]]\n[[/span]]",
                anchored(SP, "<br />\n<a name=\"a\"></a><br />", "right"),
            ),
            (
                "rc238-06",
                "[[span]]\n[[# a]]\n[[==]]\nX\n[[/==]]\n[[/span]]",
                anchored(SP, "<br />\n<a name=\"a\"></a><br />", "justify"),
            ),
            (
                "rc238-07",
                "[[size 120%]]\n[[# a]]\n[[<]]\nX\n[[/<]]\n[[/size]]",
                anchored(S120, "<br />\n<a name=\"a\"></a><br />", "left"),
            ),
            (
                "rc238-08",
                "[[span]]\n[[=]]\nX\n[[/=]]\n[[/span]]",
                anchored(SP, "<br />", "center"),
            ),
            (
                "rc238-09",
                "[[span]]\n[[# a]]\n\n[[=]]\nX\n[[/=]]\n[[/span]]",
                anchored(SP, "<br />\n<a name=\"a\"></a>", "center"),
            ),
            (
                "rc238-10",
                "[[span]]\n[[[page]]]\n[[=]]\nX\n[[/=]]\n[[/span]]",
                anchored(SP, "<br />\n<a href=\"/page\">page</a><br />", "center"),
            ),
            (
                "rc238-11",
                "[[size 120%]]\n[https://example.com Link]\n[[=]]\nX\n[[/=]]\n[[/size]]",
                anchored(
                    S120,
                    "<br />\n<a href=\"https://example.com\">Link</a><br />",
                    "center",
                ),
            ),
            (
                "rc238-12",
                "[[div]]\n[[span]]\n[[# a]]\n[[=]]\nX\n[[/=]]\n[[/span]]\n[[/div]]",
                format!(
                    "<div>{}</div>",
                    anchored(SP, "<br />\n<a name=\"a\"></a><br />", "center")
                ),
            ),
        ] {
            assert_eq!(render_wikidot(input), want, "case: {id}");
        }
    }

    #[test]
    fn wikidot_refcorr241_parity() {
        const SP: &str = "<span>";
        const S120: &str = "<span style=\"font-size:120%;\">";
        const S90: &str = "<span style=\"font-size:90%;\">";
        const SX: &str = "<span class=\"x\" style=\"color:red\">";
        const SY: &str = "<span class=\"y\">";
        const FN_REF1: &str = "<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup>";
        const FN_BLK1: &str = "<div class=\"footnotes-footer\"><div class=\"title\"><span>Footnotes</span></div><div class=\"footnote-footer\" id=\"footnote-1\"><span><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. f1</span></div></div>";

        let crossed = |s: &str, outer: &str, inner: &str| {
            format!(
                "<p>{s}<br /></span></p><div style=\"text-align: {outer};\">{s}<br />\n<br /></span><div style=\"text-align: {inner};\">{s}<br />\n<br /></span><p>{s}A</span></p></div>{s}<br />\nB<br />\n<br /></span></div>{s}<br /></span>"
            )
        };
        let bib = |s: &str| {
            format!(
                "<div class=\"bibitems\"><div class=\"title\">{s}Bibliography</span></div><div class=\"bibitem\" id=\"bibitem-1\">{s}1. Ref</span></div></div>"
            )
        };
        let render_lossy = |source: &str| {
            use crate::render::{Render, html::HtmlRender};
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut source = source.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        for (id, input, want) in [
            (
                "rc241-01",
                "[[span]]\n[[=]]\n[[>]]\nA\n[[/=]]\nB\n[[/>]]\n[[/span]]",
                crossed(SP, "center", "right"),
            ),
            (
                "rc241-02",
                "[[size 120%]]\n[[=]]\n[[>]]\nA\n[[/=]]\nB\n[[/>]]\n[[/size]]",
                crossed(S120, "center", "right"),
            ),
            (
                "rc241-03",
                "[[span]]\n[[<]]\n[[==]]\nA\n[[/<]]\nB\n[[/==]]\n[[/span]]",
                crossed(SP, "left", "justify"),
            ),
            (
                "rc241-04",
                "[[span]]\n[[# n10a]]\n[[=]]\n**cross\n[[# n10b]]\n[[>]]\ninner** //overlap\n[[/=]]\nmid//\n[[/>]]\n[[/span]]",
                format!(
                    "<p>{SP}<br />\n<a name=\"n10a\"></a><br /></span></p><div style=\"text-align: center;\">{SP}<br />\n<br /></span><p>{SP}**cross<br />\n<a name=\"n10b\"></a><br /></span></p><div style=\"text-align: right;\">{SP}<br />\n<br /></span><p>{SP}inner** //overlap</span></p></div>{SP}<br />\nmid//<br />\n<br /></span></div>{SP}<br /></span>"
                ),
            ),
            (
                "rc241-05",
                "[[=]]\n[[>]]\nA\n[[/=]]\nB\n[[/>]]",
                "<div style=\"text-align: center;\"><div style=\"text-align: right;\"><p>A</p></div><br />\nB</div>".to_owned(),
            ),
        ] {
            assert_eq!(render_lossy(input), want, "case: {id}");
        }

        for (id, input, want) in [
            (
                "rc241-06",
                "[[span]]\n[[=]]\nX[[footnote]]f1[[/footnote]]\n[[/=]]\n[[/span]]\n[[span_]]\n[[footnoteblock]]\n[[/span]]",
                format!(
                    "<p>{SP}<br /></span></p><div style=\"text-align: center;\">{SP}<br />\n<br /></span><p>{SP}X{FN_REF1}</span></p></div>{SP}<br /></span><br />\n{FN_BLK1}"
                ),
            ),
            (
                "rc241-07",
                "[[span]]\n[[=]]\nX[[footnote]]f1[[/footnote]]\n[[/=]]\n[[/span]]\n[[span]]\n[[footnoteblock]]\n[[/span]]",
                format!(
                    "<p>{SP}<br /></span></p><div style=\"text-align: center;\">{SP}<br />\n<br /></span><p>{SP}X{FN_REF1}</span></p></div>{SP}<br /></span><br />\n{SP}<br />\n<br /></span>{FN_BLK1}"
                ),
            ),
            (
                "rc241-08",
                "[[size 120%]]\n[[=]]\nX[[footnote]]f1[[/footnote]]\n[[/=]]\n[[/size]]\n[[span_]]\n[[footnoteblock]]\n[[/span]]",
                format!(
                    "<p>{S120}<br /></span></p><div style=\"text-align: center;\">{S120}<br />\n<br /></span><p>{S120}X{FN_REF1}</span></p></div>{S120}<br /></span>{FN_BLK1}"
                ),
            ),
            (
                "rc241-09",
                "[[span]]\n[[<]]\nX[[footnote]]f1[[/footnote]]\n[[/<]]\n[[/span]]\n[[span_]]\n[[footnoteblock]]\n[[/span]]",
                format!(
                    "<p>{SP}<br /></span></p><div style=\"text-align: left;\">{SP}<br />\n<br /></span><p>{SP}X{FN_REF1}</span></p></div>{SP}<br /></span><br />\n{FN_BLK1}"
                ),
            ),
            (
                "rc241-10",
                "[[span class=\"x\" style=\"color:red\"]]\n[[=]]\n**[[footnote]]fn21a[[/footnote]]** //[[footnote]]fn21b[[/footnote]]// __[[footnote]]fn21c[[/footnote]]__\n[[/=]]\n[[/span]]\n[[span_ class=\"y\"]]\n[[footnoteblock]]\n[[/span]]",
                format!(
                    "<p>{SX}<br /></span></p><div style=\"text-align: center;\">{SX}<br />\n<br /></span><p>{SX}<strong>{FN_REF1}</strong> <em><sup class=\"footnoteref\"><a id=\"footnoteref-2\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-2')\">2</a></sup></em> <span style=\"text-decoration: underline;\"><sup class=\"footnoteref\"><a id=\"footnoteref-3\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-3')\">3</a></sup></span></span></p></div><br />\n<br />\n<div class=\"footnotes-footer\"><div class=\"title\">{SY}Footnotes</span></div><div class=\"footnote-footer\" id=\"footnote-1\">{SY}<a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. fn21a</span></div><div class=\"footnote-footer\" id=\"footnote-2\">{SY}<a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-2')\">2</a>. fn21b</span></div><div class=\"footnote-footer\" id=\"footnote-3\">{SY}<a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-3')\">3</a>. fn21c</span></div></div>"
                ),
            ),
            (
                "rc241-11",
                "[[span]]\n[[=]]\nX\n[[/=]]\n[[/span]]\n[[size 90%]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/size]]",
                format!(
                    "<p>{SP}<br /></span></p><div style=\"text-align: center;\">{SP}<br />\n<br /></span><p>{SP}X</span></p></div>{SP}<br /></span><br />\n{S90}<br />\n<br /></span>{}",
                    bib(S90),
                ),
            ),
            (
                "rc241-12",
                "[[span]]\n[[=]]\nX\n[[/=]]\n[[/span]]\n[[span]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/span]]",
                format!(
                    "<p>{SP}<br /></span></p><div style=\"text-align: center;\">{SP}<br />\n<br /></span><p>{SP}X</span></p></div>{SP}<br /></span><br />\n{SP}<br />\n<br /></span>{}",
                    bib(SP),
                ),
            ),
            (
                "rc241-13",
                "[[span]]\n[[=]]\nX\n[[/=]]\n[[/span]]\n[[span_]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/span]]",
                format!(
                    "<p>{SP}<br /></span></p><div style=\"text-align: center;\">{SP}<br />\n<br /></span><p>{SP}X</span></p></div>{SP}<br /></span><br />\n{}",
                    bib(SP),
                ),
            ),
            (
                "rc241-14",
                "[[=]]\nX\n[[/=]]\n[[size 90%]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/size]]",
                format!(
                    "<div style=\"text-align: center;\"><p>X</p></div><br />\n{S90}<br />\n<br /></span>{}",
                    bib(S90),
                ),
            ),
        ] {
            assert_eq!(render_wikidot(input), want, "case: {id}");
        }
    }

    #[test]
    fn wikidot_refcorr243_parity() {
        const SP: &str = "<span>";
        const S90: &str = "<span style=\"font-size:90%;\">";
        const S110: &str = "<span style=\"font-size:110%;\">";
        const S115: &str = "<span style=\"font-size:115%;\">";
        const TBL: &str = "<table>\n<tr>\n<td><div style=\"text-align: center;\"><p>X</p></div><br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table></td>\n</tr>\n</table>";
        const NOTE: &str = "<div class=\"wiki-note\"><p><span>N</span></p></div>";
        const FN_REF1: &str = "<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup>";
        const FN_BLK1: &str = "<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. f1</div></div>";
        const BIB_PLAIN: &str = "<div class=\"bibitems\"><div class=\"title\">Bibliography</div><div class=\"bibitem\" id=\"bibitem-1\">1. Ref</div></div>";
        let bib = |open: &str| {
            format!(
                "<div class=\"bibitems\"><div class=\"title\">{open}Bibliography</span></div><div class=\"bibitem\" id=\"bibitem-1\">{open}1. Ref</span></div></div>"
            )
        };
        let fn_bib_want = format!(
            "X{FN_REF1}<a href=\"#b\"></a>{FN_BLK1}<a href=\"#c\"></a>{BIB_PLAIN}"
        );
        let render_lossy = |source: &str| {
            use crate::render::{Render, html::HtmlRender};
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let tokenization = crate::tokenize(source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        for (id, input, want) in [
            (
                "rc243-01",
                "[[span]]\n[[table]]\n[[row]]\n[[cell]]\n[[=]]\nX\n[[/=]]\n|| a || b ||\n[[/cell]]\n[[/row]]\n[[/table]]\n[[/span]]",
                TBL.to_owned(),
            ),
            (
                "rc243-02",
                "[[size 110%]]\n[[table]]\n[[row]]\n[[cell]]\n[[=]]\nX\n[[/=]]\n|| a || b ||\n[[/cell]]\n[[/row]]\n[[/table]]\n[[/size]]",
                TBL.to_owned(),
            ),
            (
                "rc243-03",
                "[[table]]\n[[row]]\n[[cell]]\n[[=]]\nX\n[[/=]]\n|| a || b ||\n[[/cell]]\n[[/row]]\n[[/table]]",
                TBL.to_owned(),
            ),
            (
                "rc243-04",
                "[[size 115%]]\n[[=]]\nX\n[[/=]]\n[[/size]]\n[[span_]]\n[[note]]\nN\n[[/note]]\n[[/span]]",
                format!(
                    "<p>{S115}<br /></span></p><div style=\"text-align: center;\">{S115}<br />\n<br /></span><p>{S115}X</span></p></div>{S115}<br /></span>{NOTE}"
                ),
            ),
            (
                "rc243-05",
                "[[span]]\n[[=]]\nX\n[[/=]]\n[[/span]]\n[[span_]]\n[[note]]\nN\n[[/note]]\n[[/span]]",
                format!(
                    "<p>{SP}<br /></span></p><div style=\"text-align: center;\">{SP}<br />\n<br /></span><p>{SP}X</span></p></div>{SP}<br /></span><br />\n{NOTE}"
                ),
            ),
            (
                "rc243-06",
                "[[span]]\n[[<]]\nX\n[[/<]]\n[[/span]]\n[[span_]]\n[[note]]\nN\n[[/note]]\n[[/span]]",
                format!(
                    "<p>{SP}<br /></span></p><div style=\"text-align: left;\">{SP}<br />\n<br /></span><p>{SP}X</span></p></div>{SP}<br /></span><br />\n{NOTE}"
                ),
            ),
            (
                "rc243-11",
                "[[size 110%]]\n[[=]]\nX\n[[/=]]\n[[/size]]\n[[span]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/span]]",
                format!(
                    "<p>{S110}<br /></span></p><div style=\"text-align: center;\">{S110}<br />\n<br /></span><p>{S110}X</span></p></div>{S110}<br /></span><br />\n{SP}<br />\n<br /></span>{}",
                    bib(SP),
                ),
            ),
            (
                "rc243-12",
                "[[size 110%]]\n[[=]]\nX\n[[/=]]\n[[/size]]\n[[size 90%]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/size]]",
                format!(
                    "<p>{S110}<br /></span></p><div style=\"text-align: center;\">{S110}<br />\n<br /></span><p>{S110}X</span></p></div>{S110}<br /></span><br />\n{S90}<br />\n<br /></span>{}",
                    bib(S90),
                ),
            ),
            (
                "rc243-13",
                "[[size 110%]]\n[[=]]\nX\n[[/=]]\n[[/size]]\n[[span_]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/span]]",
                format!(
                    "<p>{S110}<br /></span></p><div style=\"text-align: center;\">{S110}<br />\n<br /></span><p>{S110}X</span></p></div>{S110}<br /></span>{}",
                    bib(SP),
                ),
            ),
            (
                "rc243-14",
                "X[[footnote]]f1[[/footnote]]\n[[a_ href=\"#b\"]]\n[[footnoteblock]]\n[[/a]]\n[[a href=\"#c\"]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/a]]",
                fn_bib_want.clone(),
            ),
            (
                "rc243-15",
                "[[a href=\"#c\"]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/a]]",
                "<p><a href=\"#c\"></a></p><div class=\"bibitems\"><a href=\"#c\"></a><div class=\"title\">Bibliography</div><div class=\"bibitem\" id=\"bibitem-1\">1. Ref</div></div>".to_owned(),
            ),
            (
                "rc243-16",
                "X[[footnote]]f1[[/footnote]]\n[[a_ href=\"#b\"]]\n[[footnoteblock]]\n[[/a]]\n[[a_ href=\"#c\"]]\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]\n[[/a]]",
                fn_bib_want,
            ),
        ] {
            assert_eq!(render_wikidot(input), want, "case: {id}");
        }
        for (id, input, want) in [
            (
                "rc243-07",
                "[[=]]\nX\n[[/=]]\n[[span_]]\n[[note]]\nN\n[[/note]]\n[[/span]]",
                format!("[[=]]<br />\nX<br />\n[[/=]]{NOTE}"),
            ),
            (
                "rc243-08",
                "[[a href=\"#1\"]]\n[[=]]\n[[>]]\nA1\n[[/=]]\nB1\n[[/>]]\n[[/a]]\n[[a_ href=\"#2\"]]\n[[=]]\n[[>]]\nA2\n[[/=]]\nB2\n[[/>]]\n[[/a]]",
                "<p><a href=\"#1\"><br /></a></p><div style=\"text-align: center;\"><div style=\"text-align: right;\"><p>A1<br />\n[[/=]]<br />\nB1</p></div><br />\n<br />\n<a href=\"#2\">[[=]]<br />\n[[&gt;]]<br />\nA2<br />\n<br /></a></div><a href=\"#2\"><br />\nB2<br />\n[[/&gt;]]</a>".to_owned(),
            ),
            (
                "rc243-09",
                "[[a href=\"#1\"]]\n[[<]]\n[[==]]\nA1\n[[/<]]\nB1\n[[/==]]\n[[/a]]\n[[a_ href=\"#2\"]]\n[[<]]\n[[==]]\nA2\n[[/<]]\nB2\n[[/==]]\n[[/a]]",
                "<p><a href=\"#1\"><br /></a></p><div style=\"text-align: left;\"><div style=\"text-align: justify;\"><p>A1<br />\n[[/&lt;]]<br />\nB1</p></div><br />\n<br />\n<a href=\"#2\">[[&lt;]]<br />\n[[==]]<br />\nA2<br />\n<br /></a></div><a href=\"#2\"><br />\nB2<br />\n[[/==]]</a>".to_owned(),
            ),
            (
                "rc243-10",
                "[[a_ href=\"#2\"]]\n[[=]]\n[[>]]\nA2\n[[/=]]\nB2\n[[/>]]\n[[/a]]",
                "<a href=\"#2\">[[=]]<br />\n[[&gt;]]<br />\nA2<br />\n[[/=]]<br />\nB2<br />\n[[/&gt;]]</a>".to_owned(),
            ),
        ] {
            assert_eq!(render_lossy(input), want, "case: {id}");
        }
    }

    #[test]
    fn wikidot_refcorr245_parity() {
        const EX: &str = "https://example.com";
        for (id, input, want) in [
            (
                "rc245-01",
                "before _\n[[a_]]x[[/a]]",
                "before<br />\n<a href=\"\">x</a>".to_owned(),
            ),
            (
                "rc245-02",
                "before _\n[[a_ href=\"https://example.com\"]]x[[/a]]",
                format!("before<br />\n<a href=\"{EX}\">x</a>"),
            ),
            (
                "rc245-03",
                "before _\n[[a_ href=\"https://example.com\"]]x[[/a]] _\nend",
                format!("<p>before<br />\n<a href=\"{EX}\">x</a><br />\nend</p>"),
            ),
            (
                "rc245-04",
                "before _\n\n[[a_ href=\"https://example.com\"]]x[[/a]]",
                format!("before<br />\n<a href=\"{EX}\">x</a>"),
            ),
            (
                "rc245-05",
                "before  _\n[[a_ href=\"https://example.com\"]]x[[/a]]",
                format!("before<br />\n<a href=\"{EX}\">x</a>"),
            ),
            (
                "rc245-06",
                "before _\n[[a_ href=\"https://example.com\"]]outer[[a href=\"https://example.org\"]]inner[[/a]][[/a]]",
                format!(
                    "<p>before<br />\n<a href=\"{EX}\">outer</a><a href=\"https://example.org\">inner</a></p>"
                ),
            ),
            (
                "rc245-07",
                "[[a_ href=\"https://example.com\"]]x _\n[[/a]]",
                format!("<a href=\"{EX}\">x<br /></a>"),
            ),
            (
                "rc245-08",
                "[[a_ href=\"https://example.com\"]]x _\ny[[/a]]",
                format!("<a href=\"{EX}\">x<br />\ny</a>"),
            ),
            (
                "rc245-09",
                "[[size 115%]]//c _\nd//[[/size]] _\n[[a_ href=\"https://example.com\"]]##blue|e _\nf##[[/a]]",
                format!(
                    "<span style=\"font-size:115%;\"><em>c<br />\nd</em></span><br />\n<a href=\"{EX}\"><span style=\"color: blue\">e<br />\nf</span></a>"
                ),
            ),
            (
                "rc245-10",
                "before _\n[[a href=\"https://example.com\"]]x[[/a]]",
                format!("<p>before<br />\n<a href=\"{EX}\">x</a></p>"),
            ),
            (
                "rc245-11",
                "before _\n[[span_]]x[[/span]]",
                "before<br />\n<span>x</span>".to_owned(),
            ),
            (
                "rc245-12",
                "before _\n\n[[span_]]x[[/span]]",
                "before<br />\n<span>x</span>".to_owned(),
            ),
            (
                "rc245-13",
                "before _\n[[div_]]\nx\n[[/div]]",
                "before<br />\n\n<div>x</div>".to_owned(),
            ),
            (
                "rc245-14",
                "before_\n[[a_ href=\"https://example.com\"]]x[[/a]]",
                format!("before_<a href=\"{EX}\">x</a>"),
            ),
        ] {
            assert_eq!(render_wikidot(input), want, "case: {id}");
        }
    }

    #[test]
    fn wikidot_refcorr286_scored_inline_close_unwraps_blockquote_paragraph() {
        for (id, input, want) in [
            (
                "rc286-01",
                "> [[a_ href=\"/b2\"]]a1\n>> a2[[/a]]",
                "<blockquote><a href=\"/b2\">a1</a><blockquote>a2</blockquote></blockquote>",
            ),
            (
                "rc286-03",
                ">> [[a_ href=\"/b2\"]]a1\n> a2[[/a]]",
                "<blockquote><blockquote><a href=\"/b2\">a1</a></blockquote><a href=\"/b2\">a2</a></blockquote>",
            ),
            (
                "rc286-05",
                "> pre [[a_ href=\"/b2\"]]a1\n>> a2[[/a]]",
                "<blockquote><p>pre <a href=\"/b2\">a1</a></p><blockquote><a href=\"/b2\">a2</a></blockquote></blockquote>",
            ),
            (
                "rc286-07",
                "> [[span_]]s1\n>> s2[[/span]]",
                "<blockquote><span>s1</span><blockquote><span>s2</span></blockquote></blockquote>",
            ),
            (
                "rc286-08",
                "[[a_ href=\"/e7\"]]pre\n> q1[[/a]]\nafter",
                "<p><a href=\"/e7\">pre</a></p><blockquote><a href=\"/e7\">q1</a></blockquote><p>after</p>",
            ),
            (
                "rc286-10",
                "[[a_ href=\"/e7\"]]pre\n>> q1[[/a]]\nafter",
                "<p><a href=\"/e7\">pre</a></p><blockquote><a href=\"/e7\"></a><blockquote>q1</blockquote></blockquote><p>after</p>",
            ),
        ] {
            assert_eq!(render_wikidot(input), want, "case: {id}");
        }
    }

    #[test]
    fn wikidot_refcorr288_293_blockquote_anchor_depth_drop_and_continuation() {
        for (id, input, want) in [
            (
                "rc288-01",
                ">> [[a_ href=\"/a2\"]]d2\n> d1[[/a]]\n> tail",
                "<blockquote><blockquote><a href=\"/a2\">d2</a></blockquote><a href=\"/a2\"></a><p>d1tail</p></blockquote>",
            ),
            (
                "rc288-02",
                ">>> [[a_ href=\"/a2\"]]d3\n>> d2[[/a]]\n>> tail",
                "<blockquote><blockquote><blockquote><a href=\"/a2\">d3</a></blockquote><a href=\"/a2\"></a><p>d2tail</p></blockquote></blockquote>",
            ),
            (
                "rc288-03",
                "> [[a_ href=\"/a2\"]]d1\n>> d2[[/a]]\n>> tail",
                "<blockquote><a href=\"/a2\">d1</a><blockquote><p>d2tail</p></blockquote></blockquote>",
            ),
            (
                "rc288-04",
                ">> [[a_ href=\"/a2\"]]d2\n> d1[[/a]]\n> tail\nafter",
                "<blockquote><blockquote><a href=\"/a2\">d2</a></blockquote><a href=\"/a2\"></a><p>d1tail</p></blockquote><p>after</p>",
            ),
            (
                "rc293-01",
                ">>> [[a_ href=\"/m1\"]]d3\n> d1\n>> d2[[/a]]\n>> tail",
                "<blockquote><blockquote><blockquote><a href=\"/m1\">d3</a></blockquote><a href=\"/m1\"></a></blockquote><p><a href=\"/m1\">d1</a></p><blockquote><a href=\"/m1\"></a><p>d2tail</p></blockquote></blockquote>",
            ),
            (
                "rc293-02",
                ">>> [[a_ href=\"/m1\"]]d3\n>> d2\n> d1[[/a]]\n> tail",
                "<blockquote><blockquote><blockquote><a href=\"/m1\">d3</a></blockquote><a href=\"/m1\"></a><p>d2</p></blockquote><p>d1tail</p></blockquote>",
            ),
            (
                "rc293-08",
                ">> [[a_ href=\"/a1\"]]d2 _\n> d1[[/a]]\n> tail",
                "<blockquote><blockquote><a href=\"/a1\">d2<br /></a></blockquote><a href=\"/a1\"></a><p>d1tail</p></blockquote>",
            ),
            (
                "rc293-09",
                ">>> [[a_ href=\"/a1\"]]d3 _\n>> d2[[/a]]\n>> tail",
                "<blockquote><blockquote><blockquote><a href=\"/a1\">d3<br /></a></blockquote><a href=\"/a1\"></a><p>d2tail</p></blockquote></blockquote>",
            ),
            (
                "rc293-10",
                ">> [[a href=\"/a1\"]]d2 _\n> d1[[/a]]\n> tail",
                "<blockquote><blockquote><p><a href=\"/a1\">d2<br /></a></p><a href=\"/a1\"></a></blockquote><p><a href=\"/a1\">d1</a><br />\ntail</p></blockquote>",
            ),
        ] {
            assert_eq!(render_wikidot(input), want, "case: {id}");
        }
    }

    #[test]
    fn wikidot_refcorr289_826_span_scored_list_blank_line_and_bare_tail() {
        for (id, input, want) in [
            (
                "rc289-04",
                "[[span]]
[[ol_]][[li]]s1

s2

s3[[/li]]

tail1[[/ol]]
[[/span]]

para",
                "<ol>
<li><span>s1<br />
<br /></span>
<p><span>s2</span></p>

<p><span>s3tail1</span></p>
</li>
</ol><p>para</p>",
            ),
            (
                "rc289-05",
                "[[span_]]
[[ul_]][[li]]s1

s2[[/li]]
tail1[[/ul]]
[[/span]]

para",
                "<ul>
<li><span>s1<br />
<br /></span>
<p><span>s2tail1</span></p>
</li>
</ul>
para",
            ),
            (
                "rc289-06",
                "[[span_]]
[[ol_]][[li]]s1[[ul]][[li]]n1

n2[[/li]][[/ul]][[/li]]

tail1[[/ol]]
[[/span]]

para",
                "<ol>
<li><span>s1</span>
<ul>
<li><span>n1<br />
<br /></span>
<p><span>n2</span></p>
</li>
</ul>
<span>tail1</span></li>
</ol>
para",
            ),
            (
                "rc289-07",
                "[[span]]
[[ol_]][[li]]s1

s2

s3[[/li]][[/ol]]
[[/span]]

para",
                "<ol>
<li><span>s1<br />
<br /></span>
<p><span>s2</span></p>

<p><span>s3</span></p>
</li>
</ol><p>para</p>",
            ),
        ] {
            assert_eq!(render_wikidot(input), want, "case: {id}");
        }
    }

    #[test]
    fn wikidot_refcorr298_13_simple_table_multiline_scored_anchor_leaves_tail_bare() {
        assert_eq!(
            render_wikidot(
                "|| a || b ||\n[[a_ href=\"https://example.com\"]]line1\nline2[[/a]]"
            ),
            "<table class=\"wiki-content-table\">\n<tr>\n<td>a</td>\n<td>b</td>\n</tr>\n</table>\nline2",
        );
    }

    #[test]
    fn wikidot_scored_span_blank_line_list_item_parity() {
        assert_eq!(
            render_wikidot(
                "[[span_ class=\"s\"]]\n[[ol_]]\n[[li]]\ninner1\n\ninner2\n[[/li]]\n[[/ol]]\n[[/span]]"
            ),
            "<ol>\n<li><span class=\"s\">inner1<br />\n<br />\ninner2<br /></span></li>\n</ol>",
        );
        assert_eq!(
            render_wikidot(
                "[[ul_]]\n[[li]][[span_]]a\n\nb[[/li]]\n[[/ul]]\ntail[[/span]]"
            ),
            "<ul>\n<li><span>a<br />\n<br />\nb</span></li>\n</ul><span>tail</span>",
        );
        assert_eq!(
            render_wikidot(
                "[[ul_]]\n[[li]][[span]]b\n\nc[[/li]]\n[[/ul]]\ntail[[/span]]"
            ),
            "<ul>\n<li><span>b<br />\n<br /></span>\n<p><span>c</span></p>\n</li>\n</ul><span>tail</span>",
        );
        assert_eq!(
            render_wikidot(
                "[[span_]]lead\n[[ul_]]\n[[li]]a[[/span]][[/li]]\n[[li]][[span]]b\n\nc[[/li]]\n[[/ul]]\ntail[[/span]]"
            ),
            "<p><span>lead</span></p><ul>\n<li><span>a</span></li>\n<li><span>b<br />\n<br /></span>\n<p><span>c</span></p>\n</li>\n</ul><span>tail</span>",
        );
        assert_eq!(
            render_wikidot(
                "[[ul_]]\n[[li]][[span]]a[[/li]]\n[[li]]b\n\nc[[/span]] [[span_]]d\n\ne[[/li]]\n[[/ul]]\ntail[[/span]]"
            ),
            "<ul>\n<li><span>a</span></li>\n<li><span>b<br />\n<br /></span>\n<p><span>c</span> <span>d</span></p>\n<span>e</span></li>\n</ul><span>tail</span>",
        );
        assert_eq!(
            render_wikidot(
                "[[ul_]]\n[[li]][[span_]]a\n\nb\n\nc[[/li]]\n[[/ul]]\ntail[[/span]]"
            ),
            "<ul>\n<li><span>a<br />\n<br /></span>\n<p><span>b</span></p>\n<span>c</span></li>\n</ul><span>tail</span>",
        );
        assert_eq!(
            render_wikidot(
                "[[span_ style=\"color:red\"]]lead\n[[ul_]]\n[[li]]a[[/span]][[/li]]\n[[li]]b[[/li]]\n[[/ul]]"
            ),
            "<span style=\"color:red\">lead</span><ul>\n<li><span style=\"color:red\">a</span></li>\n<li>b</li>\n</ul>",
        );
        assert_eq!(
            render_wikidot(
                "[[span_ class=\"s\"]]\n[[ol_]]\n[[li]]\ninner1\n\ninner2\n[[/li]]\nlooseA\n\nlooseB\n[[/ol]]\n[[/span]]"
            ),
            "<ol>\n<li><span class=\"s\">inner1<br />\n<br /></span>\n<p><span class=\"s\">inner2<br />\nlooseA</span></p>\n<span class=\"s\">looseB</span></li>\n</ol>",
        );
        assert_eq!(
            render_wikidot("> a [[a_ href=\"https://example.com\"]]\nb\n[[/a]]"),
            "<blockquote>a <a href=\"https://example.com\"></a></blockquote><a href=\"https://example.com\">b</a>",
        );
    }

    #[test]
    fn wikidot_heading_and_block_scored_scope_parity() {
        assert_eq!(
            render_wikidot("+* Head 1\\\n[[span_]]\nplain\n[[/span]]\n\n+* Head 2"),
            "<h1><span>Head 1</span></h1>\nplain<h1><span>Head 2</span></h1>",
        );
        assert_eq!(
            render_wikidot("+* Head 1\\\n[[span_]]\nplain\n[[/span]]\n\nbar"),
            "<h1><span>Head 1</span></h1><p>plainbar</p>",
        );
        assert_eq!(
            render_wikidot(
                "+* Head A\\\n[[a_ href=\"https://example.com\"]]\nbody\n[[/a]]"
            ),
            "<h1><span>Head A<a href=\"https://example.com\"></a></span></h1><span>body</span>",
        );
        assert_eq!(
            render_wikidot(
                "before\n[[a_ href=\"https://example.com\"]]\n----\nmid\n~~~~\n[[/a]]\n\nafter"
            ),
            "before<a href=\"https://example.com\"></a><hr><p>mid</p><div style=\"clear:both; height: 0px; font-size: 1px\"></div>after",
        );
        assert_eq!(
            render_wikidot(
                "before\n[[a_ href=\"https://example.com\"]]\n> quoted\n[[/a]]\n\nafter"
            ),
            "before<a href=\"https://example.com\"></a><blockquote><p>quoted</p></blockquote>\nafter",
        );
        assert_eq!(
            render_wikidot("> a\\\n[[a_ href=\"https://example.com\"]]\n> b\n[[/a]]"),
            "<blockquote><p>a<a href=\"https://example.com\">b</a></p></blockquote>",
        );
    }

    #[test]
    fn wikidot_wave192_slot4_parity_sweep6() {
        assert_eq!(
            render_wikidot("[[div]]\nP _\n+* H1\n[[/div]]"),
            "<div>P<br />\n<br />\n<h1><span>H1</span></h1></div>",
        );
        assert_eq!(
            render_wikidot("[[note]]\nP _\n+* H1\n[[/note]]"),
            "<div class=\"wiki-note\">P<br />\n<br />\n<h1><span>H1</span></h1></div>",
        );
        assert_eq!(
            render_wikidot(
                "[[div]]\nx\n[[/div]]\\\n----\n\n[[a_ href=\"https://example.com\"]]\n[!-- c --] [[button edit text=\"e\"]]\n[[/a]]"
            ),
            "<div><p>x</p></div>\n&#8212;&#8212;<a href=\"https://example.com\"></a><a class=\"wiki-standalone-button\" href=\"javascript:;\" onclick=\"WIKIDOT.page.listeners.editClick(event)\">e</a>",
        );
        assert_eq!(
            render_wikidot(
                "+* Head A\\\n[[a_ href=\"https://example.com\"]]\nbody\n[[/a]]\n\n: t1 : d1\n: t2 : d2"
            ),
            "<h1><span>Head A<a href=\"https://example.com\"></a></span></h1><span>body: t1 : d1<br /></span><dl>\n<dt><span>t2</span></dt>\n<dd><span>d2</span></dd>\n</dl>\n",
        );
        assert_eq!(
            render_wikidot(
                ": t1 : d1\n[[a_ href=\"https://example.com\"]]\n----\n[[/a]]"
            ),
            ": t1 : d1<a href=\"https://example.com\"></a><hr>",
        );
        assert_eq!(
            render_wikidot(
                ": t1 : d1\n[[a_ href=\"https://example.com\"]]\n----\n[[/a]]\n: t2 : d2"
            ),
            "<dl>\n<dt>t1</dt>\n<dd>d1<a href=\"https://example.com\"></a><hr>: t2 : d2</dd>\n</dl>\n",
        );
        assert_eq!(
            render_wikidot(
                ": t1 : d1\n[[a_ href=\"https://example.com\"]]\n----\n[[/a]]\n\n* li1"
            ),
            "<dl>\n<dt>t1</dt>\n<dd>d1<a href=\"https://example.com\"></a><hr>* li1</dd>\n</dl>\n",
        );
        assert_eq!(
            render_wikidot(
                "> q1\n[[a_ href=\"https://example.com\"]]\nplain\n[[/a]]\n\nend"
            ),
            "<blockquote><p>q1</p></blockquote><a href=\"https://example.com\">plain</a>end",
        );
    }

    #[test]
    fn wikidot_align_led_loose_inline_scope_parity() {
        assert_eq!(
            render_wikidot(
                "[[div]]\ndivbody\n[[/div]]\n[[size 120%]]\n[[=]]\nsized center\n[[/=]]\n[[/size]]"
            ),
            "<div><p>divbody</p></div><br />\n<span style=\"font-size:120%;\"><br /></span><div style=\"text-align: center;\"><p><span style=\"font-size:120%;\">sized center</span></p></div><span style=\"font-size:120%;\"><br /></span>",
        );
        assert_eq!(
            render_wikidot(
                "[[note]]\nnotebody\n[[/note]]\n[[size 120%]]\n[[=]]\nsized center\n[[/=]]\n[[/size]]"
            ),
            "<div class=\"wiki-note\"><p>notebody</p></div><br />\n<span style=\"font-size:120%;\"><br /></span><div style=\"text-align: center;\"><p><span style=\"font-size:120%;\">sized center</span></p></div><span style=\"font-size:120%;\"><br /></span>",
        );
        assert_eq!(
            render_wikidot(
                "[[==]]\n[[/==]]\n[[a href=\"#a\"]]\n[[size 120%]]\n[[=]]\nc\n[[/=]]\n[[/size]]\n[[/a]]"
            ),
            "<div style=\"text-align: justify;\"></div><br />\n<a href=\"#a\"><br />\n<span style=\"font-size:120%;\"><br /></span></a><div style=\"text-align: center;\"><p>c</p></div><br />\n<br />\n",
        );
        assert_eq!(
            render_wikidot(
                "[[==]]\n[[/==]]\n[[size 120%]]\n[[div]]\nin div\n[[/div]]\n[[/size]]"
            ),
            "<div style=\"text-align: justify;\"></div><br />\n<span style=\"font-size:120%;\"><br />\n<br /></span><div><p><span style=\"font-size:120%;\">in div</span></p></div><span style=\"font-size:120%;\"><br /></span>",
        );
        assert_eq!(
            render_wikidot("[[==]]\n[[/==]]\n[[size 120%]]\n> in bq\n[[/size]]"),
            "<div style=\"text-align: justify;\"></div><br />\n<span style=\"font-size:120%;\"><br />\n<br /></span><blockquote><p><span style=\"font-size:120%;\">in bq</span></p></blockquote>",
        );
        assert_eq!(
            render_wikidot(
                "[[==]]\n[[/==]]\n[[size 120%]]\n[[table]][[row]][[cell]]\nc1\n[[/cell]][[/row]][[/table]]\n[[/size]]"
            ),
            "<div style=\"text-align: justify;\"></div><br />\n<span style=\"font-size:120%;\"><br />\n<br /></span><table>\n<tr>\n<td>c1</td>\n</tr>\n</table>",
        );
        assert_eq!(
            render_wikidot(
                "[[==]]\n[[/==]]\n[[size 120%]]lead\n[[div]]\nin div\n[[/div]]\n[[/size]]"
            ),
            "<div style=\"text-align: justify;\"></div><br />\n<span style=\"font-size:120%;\">lead<br />\n<br /></span><div><p><span style=\"font-size:120%;\">in div</span></p></div><span style=\"font-size:120%;\"><br /></span>",
        );
        assert_eq!(
            render_wikidot(
                "[[>]]\nr\n[[/>]]\n[[a href=\"#y\"]]\n[[div]]\nanchored div\n[[/div]]\n[[/a]]"
            ),
            "<div style=\"text-align: right;\"><p>r</p></div><br />\n<a href=\"#y\"><br />\n<br /></a><div><p>anchored div</p></div><br />\n",
        );
        assert_eq!(
            render_wikidot(
                "[[==]]\n[[/==]]\n[[size 120%]]\n[[span class=\"s\"]]\n[[div]]\nnested div\n[[/div]]\n[[/span]]\n[[/size]]"
            ),
            "<div style=\"text-align: justify;\"></div><br />\n<span style=\"font-size:120%;\"><br />\n<span class=\"s\"><br />\n<br /></span></span><div><p><span style=\"font-size:120%;\">nested div</span></p></div><span style=\"font-size:120%;\"><br /></span><br />\n",
        );
        assert_eq!(
            render_wikidot(
                "[[>]]\nr\n[[/>]]\n[[size 120%]]\n[[a href=\"#b\"]]\n[[div]]\nd\n[[/div]]\n[[/a]]\n[[/size]]"
            ),
            "<div style=\"text-align: right;\"><p>r</p></div><br />\n<span style=\"font-size:120%;\"><br />\n<a href=\"#b\"><br />\n<br /></a></span><div><p><span style=\"font-size:120%;\">d</span></p></div><span style=\"font-size:120%;\"><br />\n<br /></span>",
        );
        assert_eq!(
            render_wikidot(
                "[[size 110%]]\n[[=]]\nX\n[[/=]]\n[[/size]]\n[[span class=\"s\"]]\n[[div]]\nd\n[[/div]]\n[[/span]]"
            ),
            "<p><span style=\"font-size:110%;\"><br /></span></p><div style=\"text-align: center;\"><span style=\"font-size:110%;\"><br />\n<br /></span><p><span style=\"font-size:110%;\">X</span></p></div><span style=\"font-size:110%;\"><br /></span><br />\n<span class=\"s\"><br />\n<br /></span><div><p><span class=\"s\">d</span></p></div><span class=\"s\"><br /></span>",
        );
        assert_eq!(
            render_wikidot(
                "[[=]]\nm\n[[/=]]\n[[size 110%]]\n[[code]]\nx = 1\n[[/code]]\n[[/size]]"
            ),
            "<div style=\"text-align: center;\"><p>m</p></div><br />\n<span style=\"font-size:110%;\"><br />\n<br /></span><div class=\"code\">\n<pre><span style=\"font-size:110%;\"><code>x = 1</code></span></pre></div><span style=\"font-size:110%;\"><br /></span>",
        );
        assert_eq!(
            render_wikidot(
                "[[a]][[table]][[row]][[cell]]c[[/cell]][[/row]][[/table]]\n\n[[a]]x\n: k : v\n[[/a]]\npost[[/a]]"
            ),
            "<p><a href=\"\"></a></p><table>\n<tr>\n<td>c</td>\n</tr>\n</table><a href=\"\"></a><a href=\"\">x<br /></a><dl>\n<dt>k</dt>\n<dd>v</dd>\n</dl>\n<p><br />\npost</p>",
        );
        assert_eq!(
            render_wikidot(
                "[[a href=\"#a1\"]]\n+* h1\n++* [[a_ href=\"#k\"]]sa[[/a]]\n[[/a]]"
            ),
            "<p><a href=\"#a1\"></a></p><h1><a href=\"#a1\"><span>h1</span></a></h1><h2><a href=\"#a1\"></a><a href=\"#k\">sa</a></h2>",
        );
    }

    #[test]
    fn wikidot_wave217_slot4_bq_nested_anchor_unwrap() {
        assert_eq!(
            render_wikidot("> q1 [[a_ href=\"#a1\"]]\n>> q2\n> q3\n* li1\n[[/a]]\n> q4"),
            "<blockquote>q1 <a href=\"#a1\"></a><blockquote><p>q2</p></blockquote><p>q3</p></blockquote><ul>\n<li>li1</li>\n</ul><p>q4</p>",
        );
    }

    #[test]
    fn wikidot_frame_scored_anchor_block_wrap_parity() {
        assert_eq!(
            render_wikidot(
                "[[>]]\nline1 _\n[[a_ href=\"https://example.com\"]]\n++ Head\n----\n[[/a]]\n[[/>]]\n\nend"
            ),
            "<div style=\"text-align: right;\">line1<br />\n<a href=\"https://example.com\"></a><h2 id=\"toc0\"><a href=\"https://example.com\"><span>Head</span></a></h2><hr></div><p>end</p>",
        );
        assert_eq!(
            render_wikidot(
                "[[>]]\nline1\n[[a_ href=\"https://example.com\"]]\n++ Head\n----\n[[/a]]\n[[/>]]\n\nend"
            ),
            "<div style=\"text-align: right;\">line1 <a href=\"https://example.com\"></a><h2 id=\"toc0\"><a href=\"https://example.com\"><span>Head</span></a></h2><hr></div><p>end</p>",
        );
        assert_eq!(
            render_wikidot(
                "[[>]]\nline1 _\n[[a_ href=\"https://example.com\"]]\n----\n++ Head\n[[/a]]\n[[/>]]\n\nend"
            ),
            "<div style=\"text-align: right;\">line1<br />\n<a href=\"https://example.com\"></a><hr><h2 id=\"toc0\"><span>Head</span></h2></div><p>end</p>",
        );
        assert_eq!(
            render_wikidot(
                "[[>]]\nline1 _\n[[a_ href=\"https://example.com\"]]\n++ Head\n----\ntrail\n[[/a]]\n[[/>]]\n\nend"
            ),
            "<div style=\"text-align: right;\">line1<br />\n<a href=\"https://example.com\"></a><h2 id=\"toc0\"><a href=\"https://example.com\"><span>Head</span></a></h2><hr><p><a href=\"https://example.com\">trail</a></p></div><p>end</p>",
        );
        assert_eq!(
            render_wikidot(
                "> q1\n> [[a_ href=\"https://example.com/1\"]]\n> ++ H2\n> ----\n> [[/a]]\n> q2\n\nend"
            ),
            "<blockquote>q1 <a href=\"https://example.com/1\"></a><h2 id=\"toc0\"><a href=\"https://example.com/1\"><span>H2</span></a></h2><hr>q2</blockquote><p>end</p>",
        );
        assert_eq!(
            render_wikidot(
                "[[>]]\nline1 _\n[[a_ href=\"https://example.com\"]]\n++ Head\n~~~~\n[[/a]]\n[[/>]]\n\nend"
            ),
            "<div style=\"text-align: right;\">line1<br />\n<a href=\"https://example.com\"></a><h2 id=\"toc0\"><a href=\"https://example.com\"><span>Head</span></a></h2><div style=\"clear:both; height: 0px; font-size: 1px\"><a href=\"https://example.com\"></a></div></div><p>end</p>",
        );
        assert_eq!(
            render_wikidot(
                "[[note]]\nline1 _\n[[a_ href=\"https://example.com\"]]\n++ Head\n----\n[[/a]]\n[[/note]]\n\nend"
            ),
            "<div class=\"wiki-note\">line1<br />\n<a href=\"https://example.com\"></a><h2 id=\"toc0\"><a href=\"https://example.com\"><span>Head</span></a></h2><hr></div><p>end</p>",
        );
    }

    #[test]
    fn wikidot_refcorr335_internal_list_size_scope_keeps_post_list_break() {
        assert_eq!(
            render_wikidot(
                "[[ol]][[li]]a[[/li]][[li]][[size 115%]]big[[/size]][[/li]][[/ol]]\n\n[[[start|Home]]] tail"
            ),
            "<ol>\n<li>a</li>\n<li><span style=\"font-size:115%;\">big</span></li>\n</ol><br />\n<a href=\"/start\">Home</a> tail",
        );
    }

    #[test]
    fn wikidot_anchor_scope_raw_istack_nested_table_and_clear_float() {
        assert_eq!(
            render_wikidot(
                "[[span class=\"w0\"]]\n[[a href=\"#a1\"]]\n# @@**raw**@@\n# [[a_ href=\"#k\"]]sa[[/a]] x\n[[/a]]\n[[/span]]"
            ),
            "<p><span class=\"w0\"><br />\n<a href=\"#a1\"></a></span></p><ol>\n<li><span class=\"w0\"><a href=\"#a1\"><span style=\"white-space: pre-wrap;\">**raw**</span></a></span></li>\n<li><span class=\"w0\"><a href=\"#k\">sa</a> x</span></li>\n</ol>",
        );
        assert_eq!(
            render_wikidot(
                "[[a href=\"#a0\"]]\n[[div class=\"d1\"]]\n|| [[a_ href=\"#k\"]]sa[[/a]] || b ||\n[[/div]]\n[[/a]]"
            ),
            "<p><a href=\"#a0\"></a></p><div class=\"d1\"><a href=\"#a0\"></a><table class=\"wiki-content-table\">\n<tr>\n<td><a href=\"#k\">sa</a></td>\n<td>b</td>\n</tr>\n</table></div>",
        );
        assert_eq!(
            render_wikidot(
                "[[span class=\"w0\"]]\n[[a href=\"#a1\"]]\n# item1\n# [[a href=\"#k1\"]]k1 [[a_ href=\"#k2\"]]k2[[/a]][[/a]] tail\n[[/a]]\n[[/span]]"
            ),
            "<p><span class=\"w0\"><br />\n<a href=\"#a1\"></a></span></p><ol>\n<li><span class=\"w0\"><a href=\"#a1\">item1</a></span></li>\n<li><span class=\"w0\"><a href=\"#a1\"></a><a href=\"#k1\">k1</a> <a href=\"#k2\">k2</a> tail</span></li>\n</ol>",
        );
        assert_eq!(
            render_wikidot("* li1 [[a href=\"#a1\"]]\n----\n~~~~\n[[/a]]"),
            "<ul>\n<li>li1 <a href=\"#a1\"></a></li>\n</ul><hr><div style=\"clear:both; height: 0px; font-size: 1px\"><a href=\"#a1\"></a></div><p><a href=\"#a1\"></a></p>",
        );
    }

    #[test]
    fn wikidot_heading_deflist_crossed_inline_and_clear_float_trailing_space() {
        assert_eq!(
            render_wikidot("+* Head 1\\\n[[span_]]\nplain\n[[/span]] \n\n+* Head 2"),
            "<h1><span>Head 1</span></h1><p>plain</p><h1><span>Head 2</span></h1>",
        );
        assert_eq!(
            render_wikidot(
                "+* Head A\\\n[[a href=\"https://example.com\"]]\nbody\n[[/a]]"
            ),
            "<h1><span>Head A<a href=\"https://example.com\"></a></span></h1><p><span>body<br /></span></p>",
        );
        assert_eq!(
            render_wikidot(
                ": t1 : d1 [[span_ class=\"s1\"]]y1[[/span]]\n[[a href=\"#w1\"]]\nbody\n[[/a]]"
            ),
            "<dl>\n<dt>t1</dt>\n<dd>d1 <span class=\"s1\">y1</span><a href=\"#w1\"></a></dd>\n</dl>\n<p><a href=\"#w1\">body<br /></a></p>",
        );
        assert_eq!(
            render_wikidot(
                "* li1 [[a_ href=\"#a1\"]]\n----\n~~~~\n[[/a]]\n: t1 : d1 [[span_ class=\"s1\"]]\n~~~~<\n----\n[[/span]]"
            ),
            "<ul>\n<li>li1 <a href=\"#a1\"></a><hr></li>\n</ul><div style=\"clear:both; height: 0px; font-size: 1px\"></div>: t1 : d1<div style=\"clear:left; height: 0px; font-size: 1px\"></div><hr>",
        );
    }
}
