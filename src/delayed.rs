//! Typed delayed input for runtime-generated ListPages values.
//!
//! Generated values are represented out of band from authored text. They
//! therefore cannot terminate or create authored syntax while FTML is parsing
//! the List-mode stream.

mod list_pages;
mod row;
mod seam;
#[cfg(all(test, feature = "html"))]
mod seam_equivalence;
#[cfg(test)]
mod tests;
mod toc;

pub use self::list_pages::{
    ListPagesRepeatedBody, ListPagesTemplate, parse_list_pages_template,
};

use self::row::{DelayedConditional, DelayedParserFunction, RowTemplate};
use crate::data::{PageInfo, PageRef};
use crate::layout::Layout;
use crate::parsing::{ParseError, decode_semicolon_entities, parse};
#[cfg(feature = "html")]
use crate::render::html::{HtmlOutput, HtmlRender};
#[cfg(feature = "html")]
use crate::render::{
    LegacyResolverHandle, PageExistenceResolver, RenderHandle, SHARED_HANDLE,
    UserInfoResolver,
};
use crate::settings::{WikitextMode, WikitextSettings};
use crate::tokenizer::{Tokenization, tokenize_delayed_segments};
use crate::tree::{
    AnchorTarget, AttributeMap, ColorElement, Element, FloatAlignment, ImageElement,
    ImageSource, LinkLabel, LinkLocation, LinkType, ListItem, ModuleInvocationRef,
    PartialElement, SyntaxTree, run_on_bounded_tree_stack,
    tree_requires_bounded_tree_stack,
};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::ops::Range;

/// Stable identifier for one generated value in a delayed stream.
#[derive(
    Serialize, Deserialize, Debug, Copy, Clone, Hash, PartialEq, Eq, PartialOrd, Ord,
)]
pub struct SlotId(u32);

impl SlotId {
    #[inline]
    pub const fn new(value: u32) -> Self {
        Self(value)
    }
}

/// The closed set of generated List-mode semantics.
#[derive(Serialize, Deserialize, Debug, Copy, Clone, Hash, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum GeneratedKind {
    PageLink,
    TagLinks,
}

/// Provenance of an ordinary text segment.
#[derive(Serialize, Deserialize, Debug, Copy, Clone, Hash, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum TextOrigin {
    Authored,
    RuntimeScalar,
    /// Source-identical text retained by a runtime substitution pass.
    ///
    /// Unlike `RuntimeScalar`, these bytes still participate in ordinary
    /// source grammar (for example, as a link target). Their provenance
    /// remains observable so block owners whose live behavior recovers around
    /// delayed values can preserve the complete owner as literal text.
    RuntimeLiteral,
}

/// One generated occurrence in the original source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedInput {
    pub source_range: Range<usize>,
    pub id: SlotId,
    pub kind: GeneratedKind,
    pub occurrence: u32,
}

/// A typed segment of one delayed List-mode input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputSegment {
    Text {
        source_range: Range<usize>,
        origin: TextOrigin,
    },
    Generated(GeneratedInput),
}

impl InputSegment {
    #[inline]
    pub fn text(source_range: Range<usize>, origin: TextOrigin) -> Self {
        Self::Text {
            source_range,
            origin,
        }
    }

    #[inline]
    pub fn generated(input: GeneratedInput) -> Self {
        Self::Generated(input)
    }

    fn source_range(&self) -> &Range<usize> {
        match self {
            Self::Text { source_range, .. } => source_range,
            Self::Generated(input) => &input.source_range,
        }
    }
}

/// Validated segmented source for one List-mode parse.
#[derive(Debug, Clone)]
pub struct DelayedInput<'t> {
    segments: Vec<InputSegment>,
    tokenization: Tokenization<'t>,
}

impl<'t> DelayedInput<'t> {
    pub fn new(
        source: &'t str,
        segments: Vec<InputSegment>,
    ) -> Result<Self, DelayedError> {
        crate::work::observe_input(source.len());
        if segments.is_empty() {
            return Err(DelayedError::InvalidSegments);
        }
        let mut cursor = 0;
        let mut occurrences = BTreeSet::new();
        for segment in &segments {
            let range = segment.source_range();
            if range.start != cursor
                || range.start > range.end
                || range.end > source.len()
                || !source.is_char_boundary(range.start)
                || !source.is_char_boundary(range.end)
            {
                return Err(DelayedError::InvalidSegments);
            }
            if let InputSegment::Generated(input) = segment
                && (!occurrences.insert((input.id, input.occurrence))
                    || input.source_range.is_empty())
            {
                return Err(DelayedError::InvalidSegments);
            }
            cursor = range.end;
        }
        if cursor != source.len() {
            return Err(DelayedError::InvalidSegments);
        }
        let mut coalesced = Vec::with_capacity(segments.len());
        for segment in segments {
            match (coalesced.last_mut(), &segment) {
                (
                    Some(InputSegment::Text {
                        source_range,
                        origin,
                    }),
                    InputSegment::Text {
                        source_range: next_range,
                        origin: next_origin,
                    },
                ) if *origin == *next_origin && source_range.end == next_range.start => {
                    source_range.end = next_range.end;
                }
                _ => coalesced.push(segment),
            }
        }
        let tokenization = tokenize_delayed_segments(source, &coalesced);
        Ok(Self {
            segments: coalesced,
            tokenization,
        })
    }

    #[inline]
    pub(crate) fn segments(&self) -> &[InputSegment] {
        &self.segments
    }

    #[inline]
    pub(crate) fn tokenization(&self) -> &Tokenization<'t> {
        &self.tokenization
    }
}

/// One resolved tag identity. FTML, rather than the caller, owns its URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedTagRef<'a> {
    pub tag: Cow<'a, str>,
}

/// Closed generated values accepted by FTML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeneratedValue<'a> {
    PageLink {
        page: PageRef,
        label: Cow<'a, str>,
    },
    TagLinks {
        tags: Cow<'a, [ResolvedTagRef<'a>]>,
        separator: Cow<'a, str>,
    },
}

impl GeneratedValue<'_> {
    fn kind(&self) -> GeneratedKind {
        match self {
            Self::PageLink { .. } => GeneratedKind::PageLink,
            Self::TagLinks { .. } => GeneratedKind::TagLinks,
        }
    }
}

/// Candidate runtime bindings. They are sealed atomically against a parsed
/// schema before any syntax tree is returned for rendering.
#[derive(Debug, Clone)]
pub struct SlotBindings<'a> {
    values: BTreeMap<SlotId, GeneratedValue<'a>>,
    row_tags: Option<&'a [Cow<'a, str>]>,
    row_values: HashMap<&'a str, &'a str>,
}

impl<'a> SlotBindings<'a> {
    pub fn new(values: Vec<(SlotId, GeneratedValue<'a>)>) -> Result<Self, DelayedError> {
        let expected = values.len();
        let values = values.into_iter().collect::<BTreeMap<_, _>>();
        if values.len() != expected {
            return Err(DelayedError::DuplicateBinding);
        }
        Ok(Self {
            values,
            ..Self::empty()
        })
    }

    pub fn empty() -> Self {
        Self {
            values: BTreeMap::new(),
            row_tags: None,
            row_values: HashMap::new(),
        }
    }

    /// Supply the selected page's tags and scalar values for this row.
    ///
    /// Names exclude the surrounding `%%`. Values are data and cannot contribute parser-function delimiters or wikitext syntax; values inserted into enabled `[[html]]` blocks are HTML escaped. The last duplicate wins.
    pub fn with_row_context(
        mut self,
        tags: &'a [Cow<'a, str>],
        variables: &[(&'a str, &'a str)],
    ) -> Self {
        self.row_tags = Some(tags);
        self.row_values = variables.iter().copied().collect();
        self
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct DelayedElement<'t> {
    node: DelayedNode<'t>,
}

const _: () = assert!(size_of::<DelayedElement<'static>>() <= 24);

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
enum DelayedNode<'t> {
    Conditional(Box<DelayedConditional<'t>>),
    ParserFunction(Box<DelayedParserFunction<'t>>),
    Active {
        id: SlotId,
        kind: GeneratedKind,
    },
    Suppressed {
        slots: Box<[(SlotId, GeneratedKind)]>,
    },
    TypographyBoundary,
    DiscardedControlBoundary,
    WikidotDiscardedControlBeforeFootnote,
    WikidotLineLeadingSpace,
    RuntimeText(Box<Cow<'t, str>>),
    Raw {
        atoms: Box<[RecoveryAtom<'t>]>,
    },
    Shell {
        atoms: Box<[RecoveryAtom<'t>]>,
    },
    PageConditionalRecovery {
        id: SlotId,
        false_branch: Box<Cow<'t, str>>,
    },
    TagExternalLabel {
        id: SlotId,
        url: Box<Cow<'t, str>>,
    },
    TagImage(Box<DelayedTagImage<'t>>),
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub(crate) struct DelayedTagImage<'t> {
    pub(crate) source: ImageSource<'t>,
    pub(crate) link: Option<LinkLocation<'t>>,
    pub(crate) target: Option<AnchorTarget>,
    pub(crate) alignment: Option<FloatAlignment>,
    pub(crate) attributes: AttributeMap<'t>,
    pub(crate) attribute: GeneratedImageAttribute,
    pub(crate) suffix: Cow<'t, str>,
    pub(crate) id: SlotId,
}

#[derive(Serialize, Deserialize, Debug, Copy, Clone, PartialEq, Eq)]
pub(crate) enum GeneratedImageAttribute {
    Alt,
    Link,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
enum RecoveryAtom<'t> {
    Source(Cow<'t, str>),
    LegacySource { id: SlotId, kind: GeneratedKind },
    Active { id: SlotId, kind: GeneratedKind },
    LineBreak,
}

impl<'t> DelayedElement<'t> {
    pub(crate) fn active(id: SlotId, kind: GeneratedKind) -> Self {
        Self {
            node: DelayedNode::Active { id, kind },
        }
    }

    pub(crate) fn suppressed(generated: &[GeneratedInput]) -> Self {
        Self {
            node: DelayedNode::Suppressed {
                slots: generated
                    .iter()
                    .map(|slot| (slot.id, slot.kind))
                    .collect::<Vec<_>>()
                    .into_boxed_slice(),
            },
        }
    }

    pub(crate) fn runtime_text(text: &'t str) -> Self {
        Self {
            node: DelayedNode::RuntimeText(Box::new(Cow::Borrowed(text))),
        }
    }

    pub(crate) fn typography_boundary() -> Self {
        Self {
            node: DelayedNode::TypographyBoundary,
        }
    }

    pub(crate) fn discarded_control_boundary() -> Self {
        Self {
            node: DelayedNode::DiscardedControlBoundary,
        }
    }

    pub(crate) fn wikidot_discarded_control_before_footnote() -> Self {
        Self {
            node: DelayedNode::WikidotDiscardedControlBeforeFootnote,
        }
    }

    pub(crate) fn wikidot_line_leading_space() -> Self {
        Self {
            node: DelayedNode::WikidotLineLeadingSpace,
        }
    }

    pub(crate) fn is_typography_boundary(&self) -> bool {
        matches!(&self.node, DelayedNode::TypographyBoundary)
    }

    pub(crate) fn is_discarded_control_boundary(&self) -> bool {
        matches!(&self.node, DelayedNode::DiscardedControlBoundary)
    }

    pub(crate) fn is_wikidot_line_leading_space(&self) -> bool {
        matches!(&self.node, DelayedNode::WikidotLineLeadingSpace)
    }

    pub(crate) fn is_invisible_boundary(&self) -> bool {
        matches!(
            &self.node,
            DelayedNode::TypographyBoundary
                | DelayedNode::DiscardedControlBoundary
                | DelayedNode::WikidotLineLeadingSpace
        )
    }

    pub(crate) fn is_wikidot_discarded_control_before_footnote(&self) -> bool {
        matches!(
            &self.node,
            DelayedNode::WikidotDiscardedControlBeforeFootnote
        )
    }

    pub(crate) fn is_suppression_seam(&self) -> bool {
        matches!(
            &self.node,
            DelayedNode::Suppressed { .. }
                | DelayedNode::TypographyBoundary
                | DelayedNode::DiscardedControlBoundary
        )
    }

    pub(crate) fn is_generated_suppression(&self) -> bool {
        matches!(&self.node, DelayedNode::Suppressed { .. })
    }

    pub(crate) fn is_empty_suppression(&self) -> bool {
        matches!(&self.node, DelayedNode::Suppressed { slots } if slots.is_empty())
    }

    pub(crate) fn raw(
        source: &'t str,
        content_range: Range<usize>,
        generated: &[GeneratedInput],
    ) -> Self {
        let mut atoms = Vec::with_capacity(generated.len() * 2 + 1);
        let mut cursor = content_range.start;
        for slot in generated {
            debug_assert!(slot.source_range.start >= cursor);
            debug_assert!(slot.source_range.end <= content_range.end);
            if cursor < slot.source_range.start {
                atoms.push(RecoveryAtom::Source(decode_semicolon_entities(
                    &source[cursor..slot.source_range.start],
                )));
            }
            atoms.push(RecoveryAtom::LegacySource {
                id: slot.id,
                kind: slot.kind,
            });
            cursor = slot.source_range.end;
        }
        if cursor < content_range.end {
            atoms.push(RecoveryAtom::Source(decode_semicolon_entities(
                &source[cursor..content_range.end],
            )));
        }
        Self {
            node: DelayedNode::Raw {
                atoms: atoms.into_boxed_slice(),
            },
        }
    }

    pub(crate) fn tag_image(image: DelayedTagImage<'t>) -> Self {
        Self {
            node: DelayedNode::TagImage(Box::new(image)),
        }
    }

    pub(crate) fn shell(
        source: &'t str,
        owner_range: Range<usize>,
        generated: &[GeneratedInput],
    ) -> Self {
        let mut atoms = Vec::with_capacity(generated.len() * 3 + 1);
        let mut cursor = owner_range.start;
        for slot in generated {
            debug_assert!(slot.source_range.start >= cursor);
            debug_assert!(slot.source_range.end <= owner_range.end);
            append_shell_source(&mut atoms, &source[cursor..slot.source_range.start]);
            atoms.push(RecoveryAtom::Active {
                id: slot.id,
                kind: slot.kind,
            });
            cursor = slot.source_range.end;
        }
        append_shell_source(&mut atoms, &source[cursor..owner_range.end]);
        Self {
            node: DelayedNode::Shell {
                atoms: atoms.into_boxed_slice(),
            },
        }
    }

    pub(crate) fn page_conditional_recovery(id: SlotId, false_branch: &'t str) -> Self {
        Self {
            node: DelayedNode::PageConditionalRecovery {
                id,
                false_branch: Box::new(decode_semicolon_entities(false_branch)),
            },
        }
    }

    pub(crate) fn tag_external_label(id: SlotId, url: Cow<'t, str>) -> Self {
        Self {
            node: DelayedNode::TagExternalLabel {
                id,
                url: Box::new(url),
            },
        }
    }

    pub(crate) fn image_alignment(&self) -> Option<Option<FloatAlignment>> {
        match &self.node {
            DelayedNode::TagImage(image) => Some(image.alignment),
            _ => None,
        }
    }

    fn occurrence_count(&self) -> usize {
        match &self.node {
            DelayedNode::Active { .. }
            | DelayedNode::PageConditionalRecovery { .. }
            | DelayedNode::TagExternalLabel { .. }
            | DelayedNode::TagImage(_) => 1,
            DelayedNode::Suppressed { slots } => slots.len(),
            DelayedNode::Conditional(_)
            | DelayedNode::ParserFunction(_)
            | DelayedNode::TypographyBoundary
            | DelayedNode::DiscardedControlBoundary
            | DelayedNode::WikidotDiscardedControlBeforeFootnote
            | DelayedNode::WikidotLineLeadingSpace
            | DelayedNode::RuntimeText(_) => 0,
            DelayedNode::Raw { atoms } | DelayedNode::Shell { atoms } => atoms
                .iter()
                .filter(|atom| {
                    matches!(
                        atom,
                        RecoveryAtom::LegacySource { .. } | RecoveryAtom::Active { .. }
                    )
                })
                .count(),
        }
    }

    fn active_tag_links_are_empty(
        &self,
        bindings: &BTreeMap<SlotId, GeneratedValue<'_>>,
    ) -> bool {
        let DelayedNode::Active {
            id,
            kind: GeneratedKind::TagLinks,
        } = self.node
        else {
            return false;
        };
        matches!(
            bindings.get(&id),
            Some(GeneratedValue::TagLinks { tags, .. }) if tags.is_empty()
        )
    }

    pub(crate) fn to_owned(&self) -> DelayedElement<'static> {
        let node = match &self.node {
            DelayedNode::Conditional(gate) => {
                DelayedNode::Conditional(Box::new(gate.as_ref().to_owned()))
            }
            DelayedNode::ParserFunction(function) => {
                DelayedNode::ParserFunction(Box::new(function.as_ref().to_owned()))
            }
            DelayedNode::Active { id, kind } => DelayedNode::Active {
                id: *id,
                kind: *kind,
            },
            DelayedNode::Suppressed { slots } => DelayedNode::Suppressed {
                slots: slots.clone(),
            },
            DelayedNode::TypographyBoundary => DelayedNode::TypographyBoundary,
            DelayedNode::DiscardedControlBoundary => {
                DelayedNode::DiscardedControlBoundary
            }
            DelayedNode::WikidotDiscardedControlBeforeFootnote => {
                DelayedNode::WikidotDiscardedControlBeforeFootnote
            }
            DelayedNode::WikidotLineLeadingSpace => DelayedNode::WikidotLineLeadingSpace,
            DelayedNode::RuntimeText(text) => {
                DelayedNode::RuntimeText(Box::new(Cow::Owned(text.to_string())))
            }
            DelayedNode::Raw { atoms } => DelayedNode::Raw {
                atoms: owned_recovery_atoms(atoms),
            },
            DelayedNode::Shell { atoms } => DelayedNode::Shell {
                atoms: owned_recovery_atoms(atoms),
            },
            DelayedNode::PageConditionalRecovery { id, false_branch } => {
                DelayedNode::PageConditionalRecovery {
                    id: *id,
                    false_branch: Box::new(Cow::Owned(false_branch.to_string())),
                }
            }
            DelayedNode::TagExternalLabel { id, url } => DelayedNode::TagExternalLabel {
                id: *id,
                url: Box::new(Cow::Owned(url.to_string())),
            },
            DelayedNode::TagImage(image) => {
                DelayedNode::TagImage(Box::new(DelayedTagImage {
                    source: image.source.to_owned(),
                    link: image.link.as_ref().map(LinkLocation::to_owned),
                    target: image.target,
                    alignment: image.alignment,
                    attributes: image.attributes.to_owned(),
                    attribute: image.attribute,
                    suffix: Cow::Owned(image.suffix.to_string()),
                    id: image.id,
                }))
            }
        };
        DelayedElement { node }
    }
}

/// Parsed delayed stream. Its syntax tree cannot be rendered until bindings
/// match the complete generated schema.
#[derive(Debug, Clone)]
pub struct DelayedSyntaxTree<'t> {
    tree: DelayedTree<'t>,
    schema: BTreeMap<SlotId, GeneratedKind>,
    expected_occurrences: usize,
    layout: Layout,
}

#[derive(Debug, Clone)]
enum DelayedTree<'t> {
    Parsed {
        tree: Box<SyntaxTree<'t>>,
        delayed_toc_entries: Vec<usize>,
        errors: Vec<ParseError>,
        wikidot_typography: bool,
    },
    Row(RowTemplate<'t>),
}

impl<'t> DelayedSyntaxTree<'t> {
    /// Parser recovery diagnostics remain observable but do not by themselves
    /// reject a delayed tree. Wikidot recovery is part of the List-mode
    /// compatibility contract. Binding still fails atomically unless every
    /// generated occurrence was captured by a closed delayed owner. Row templates
    /// are parsed after branch selection, so they have no pre-bind diagnostics.
    pub fn errors(&self) -> &[ParseError] {
        match &self.tree {
            DelayedTree::Parsed { errors, .. } => errors,
            DelayedTree::Row(_) => &[],
        }
    }

    pub fn bind(
        &self,
        bindings: &SlotBindings<'_>,
    ) -> Result<BoundDelayedSyntaxTree, DelayedError> {
        self.bind_with_settings(
            bindings,
            &WikitextSettings::from_mode(WikitextMode::List, Layout::Wikijump),
        )
    }

    pub fn bind_with_settings(
        &self,
        bindings: &SlotBindings<'_>,
        settings: &WikitextSettings,
    ) -> Result<BoundDelayedSyntaxTree, DelayedError> {
        if bindings.values.len() != self.schema.len() {
            return Err(DelayedError::BindingSchemaMismatch);
        }
        for (id, kind) in &self.schema {
            let Some(value) = bindings.values.get(id) else {
                return Err(DelayedError::BindingSchemaMismatch);
            };
            if value.kind() != *kind {
                return Err(DelayedError::BindingSchemaMismatch);
            }
        }

        let (len, toc_count) = match &self.tree {
            DelayedTree::Parsed {
                tree,
                delayed_toc_entries,
                ..
            } => (tree.wikitext_len, delayed_toc_entries.len()),
            DelayedTree::Row(template) => (template.source_len(), 0),
        };
        let units = binding_admission_units(len, toc_count, bindings)?;
        crate::parsing::admit_units(units, settings, || {
            Ok(match &self.tree {
                DelayedTree::Parsed {
                    tree,
                    delayed_toc_entries,
                    wikidot_typography,
                    ..
                } => bind_owned_tree(
                    tree.as_ref().to_owned(),
                    bindings,
                    self.expected_occurrences,
                    *wikidot_typography,
                    self.layout,
                    delayed_toc_entries.clone(),
                ),
                DelayedTree::Row(template) => template.bind(bindings),
            })
        })?
    }
}

fn bind_owned_tree(
    tree: SyntaxTree<'static>,
    bindings: &SlotBindings<'_>,
    expected_occurrences: usize,
    wikidot_typography: bool,
    layout: Layout,
    delayed_toc_entries: Vec<usize>,
) -> Result<BoundDelayedSyntaxTree, DelayedError> {
    let needs_stack = tree_requires_bounded_tree_stack(&tree);
    let bind = move || {
        bind_delayed_tree(
            tree,
            bindings,
            expected_occurrences,
            wikidot_typography,
            layout,
            delayed_toc_entries,
        )
    };
    if needs_stack {
        run_on_bounded_tree_stack("ftml-delayed-bind", bind)
    } else {
        bind()
    }
}

fn check_budget() -> Result<(), DelayedError> {
    match crate::work::exhaustion() {
        None => Ok(()),
        Some(error) => Err(error.into()),
    }
}

fn checked_add_units(lhs: usize, rhs: usize) -> Result<usize, DelayedError> {
    lhs.checked_add(rhs).ok_or(DelayedError::InputTooLarge)
}

fn checked_gen_add(lhs: usize, rhs: usize) -> Result<usize, DelayedError> {
    lhs.checked_add(rhs).ok_or(DelayedError::WorkBudgetExceeded)
}

fn checked_gen_mul(lhs: usize, rhs: usize) -> Result<usize, DelayedError> {
    lhs.checked_mul(rhs).ok_or(DelayedError::WorkBudgetExceeded)
}

fn binding_admission_units(
    wikitext_len: usize,
    toc_entries: usize,
    bindings: &SlotBindings<'_>,
) -> Result<usize, DelayedError> {
    let mut total = checked_add_units(wikitext_len, toc_entries)?;
    for value in bindings.values.values() {
        let value_units = match value {
            GeneratedValue::PageLink { page, label } => {
                let mut size = checked_add_units(
                    page.page.len(),
                    page.site.as_ref().map_or(0, String::len),
                )?;
                size =
                    checked_add_units(size, page.extra.as_ref().map_or(0, String::len))?;
                checked_add_units(size, label.len())?
            }
            GeneratedValue::TagLinks { tags, separator } => {
                let mut size = separator.len();
                for tag in tags.iter() {
                    size = checked_add_units(size, tag.tag.len())?;
                }
                size
            }
        };
        total = checked_add_units(total, value_units)?;
    }
    Ok(total)
}

fn charge_generated(bytes: usize) -> Result<(), DelayedError> {
    crate::work::record_work(bytes);
    check_budget()
}

fn bind_delayed_tree(
    mut tree: SyntaxTree<'static>,
    bindings: &SlotBindings<'_>,
    expected_occurrences: usize,
    wikidot_typography: bool,
    layout: Layout,
    delayed_toc_entries: Vec<usize>,
) -> Result<BoundDelayedSyntaxTree, DelayedError> {
    check_budget()?;
    let mut resolved_occurrences = 0usize;
    resolve_bound_suppressions(
        &mut tree.elements,
        &bindings.values,
        &mut resolved_occurrences,
        wikidot_typography,
    )?;
    resolve_bound_suppressions(
        &mut tree.table_of_contents,
        &bindings.values,
        &mut resolved_occurrences,
        wikidot_typography,
    )?;
    for footnote in &mut tree.footnotes {
        resolve_bound_suppressions(
            footnote,
            &bindings.values,
            &mut resolved_occurrences,
            wikidot_typography,
        )?;
    }
    for bibliography in tree.bibliographies.slice_mut() {
        for (_, elements) in bibliography.slice_mut() {
            resolve_bound_suppressions(
                elements,
                &bindings.values,
                &mut resolved_occurrences,
                wikidot_typography,
            )?;
        }
    }
    resolve_elements(
        &mut tree.elements,
        &bindings.values,
        &mut resolved_occurrences,
    )?;
    resolve_elements(
        &mut tree.table_of_contents,
        &bindings.values,
        &mut resolved_occurrences,
    )?;
    for footnote in &mut tree.footnotes {
        resolve_elements(footnote, &bindings.values, &mut resolved_occurrences)?;
    }
    for bibliography in tree.bibliographies.slice_mut() {
        for (_, elements) in bibliography.slice_mut() {
            resolve_elements(elements, &bindings.values, &mut resolved_occurrences)?;
        }
    }
    if resolved_occurrences != expected_occurrences
        || elements_contain_delayed(&tree.elements)
        || elements_contain_delayed(&tree.table_of_contents)
        || tree
            .footnotes
            .iter()
            .any(|footnote| elements_contain_delayed(footnote))
        || tree.bibliographies.slice().iter().any(|bibliography| {
            bibliography
                .slice()
                .iter()
                .any(|(_, elements)| elements_contain_delayed(elements))
        })
    {
        return Err(DelayedError::UnresolvedGeneratedOwner);
    }
    check_budget()?;
    Ok(BoundDelayedSyntaxTree {
        tree,
        delayed_toc_entries,
        layout,
    })
}

/// Bound delayed syntax. Construction is possible only through schema sealing.
#[derive(Debug, Clone)]
#[cfg_attr(not(feature = "html"), allow(dead_code))]
pub struct BoundDelayedSyntaxTree {
    tree: SyntaxTree<'static>,
    delayed_toc_entries: Vec<usize>,
    layout: Layout,
}

impl BoundDelayedSyntaxTree {
    /// Discovers resources in the bound tree before rendering.
    pub fn resources(&self) -> Vec<crate::tree::ResourceRef<'_>> {
        self.tree.resources()
    }

    /// Discovers all galleries in the bound tree.
    pub fn galleries(&self) -> Vec<&crate::tree::Gallery<'_>> {
        self.tree.galleries()
    }

    pub fn module_invocations(&self) -> Vec<ModuleInvocationRef<'_>> {
        self.tree.module_invocations(self.layout)
    }
}

#[cfg(feature = "html")]
impl BoundDelayedSyntaxTree {
    pub fn render_html(
        &self,
        page_info: &PageInfo,
        settings: &WikitextSettings,
    ) -> SealedFragment {
        self.render_html_with_handle(page_info, settings, &SHARED_HANDLE)
    }

    pub fn render_html_with_handle(
        &self,
        page_info: &PageInfo,
        settings: &WikitextSettings,
        handle: &dyn RenderHandle,
    ) -> SealedFragment {
        let mut tree = self.tree.clone();
        toc::bind_labels(
            &mut tree,
            &self.delayed_toc_entries,
            page_info,
            settings,
            handle,
        );
        SealedFragment {
            output: HtmlRender.render_with_handle(&tree, page_info, settings, handle),
            html_blocks: tree.html_blocks,
            footnote_count: tree.footnotes.len(),
        }
    }

    pub fn render_html_with_page_existence(
        &self,
        page_info: &PageInfo,
        settings: &WikitextSettings,
        page_existence: &dyn PageExistenceResolver,
    ) -> SealedFragment {
        self.render_html_with_resolvers(
            page_info,
            settings,
            page_existence,
            &SHARED_HANDLE,
        )
    }

    pub fn render_html_with_user_info(
        &self,
        page_info: &PageInfo,
        settings: &WikitextSettings,
        user_info: &dyn UserInfoResolver,
    ) -> SealedFragment {
        self.render_html_with_resolvers(page_info, settings, &SHARED_HANDLE, user_info)
    }

    pub fn render_html_with_resolvers(
        &self,
        page_info: &PageInfo,
        settings: &WikitextSettings,
        page_existence: &dyn PageExistenceResolver,
        user_info: &dyn UserInfoResolver,
    ) -> SealedFragment {
        let handle = LegacyResolverHandle::new(page_existence, user_info);
        self.render_html_with_handle(page_info, settings, &handle)
    }
}

/// FTML-rendered output with no public constructor.
#[cfg(feature = "html")]
#[derive(Debug)]
pub struct SealedFragment {
    output: HtmlOutput,
    html_blocks: Vec<Cow<'static, str>>,
    footnote_count: usize,
}

#[cfg(feature = "html")]
impl SealedFragment {
    pub fn body(&self) -> &str {
        &self.output.body
    }

    pub fn styles(&self) -> &[String] {
        &self.output.styles
    }

    pub fn html_blocks(&self) -> &[Cow<'static, str>] {
        &self.html_blocks
    }

    /// Number of footnotes owned by the fragment's syntax tree.
    pub fn footnote_count(&self) -> usize {
        self.footnote_count
    }

    pub fn resource_requirements(
        &self,
    ) -> &[crate::render::html::HtmlResourceRequirement] {
        &self.output.resource_requirements
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DelayedError {
    InvalidSegments,
    DuplicateBinding,
    BindingSchemaMismatch,
    UnresolvedGeneratedOwner,
    WrongMode,
    InputTooLarge,
    WorkBudgetExceeded,
}

impl From<crate::work::Exhaustion> for DelayedError {
    fn from(error: crate::work::Exhaustion) -> Self {
        match error {
            crate::work::Exhaustion::InputTooLarge => Self::InputTooLarge,
            crate::work::Exhaustion::WorkBudgetExceeded => Self::WorkBudgetExceeded,
        }
    }
}

impl fmt::Display for DelayedError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl std::error::Error for DelayedError {}

pub fn parse_delayed_list<'t>(
    input: &'t DelayedInput<'t>,
    page_info: &'t PageInfo<'t>,
    settings: &'t WikitextSettings,
) -> Result<DelayedSyntaxTree<'t>, DelayedError> {
    if settings.mode != WikitextMode::List {
        return Err(DelayedError::WrongMode);
    }
    let mut schema = BTreeMap::new();
    let mut expected_occurrences = 0usize;
    for segment in input.segments() {
        if let InputSegment::Generated(generated) = segment {
            expected_occurrences += 1;
            if let Some(previous) = schema.insert(generated.id, generated.kind)
                && previous != generated.kind
            {
                return Err(DelayedError::InvalidSegments);
            }
        }
    }
    let template = if RowTemplate::may_have_controls(input) {
        let len = input.tokenization().full_text().len();
        crate::parsing::admit_units(len, settings, || {
            Ok(RowTemplate::compile(input, page_info, settings))
        })??
    } else {
        None
    };
    let tree = if let Some(template) = template {
        DelayedTree::Row(template)
    } else {
        let (tree, errors) = parse_tree(input, page_info, settings);
        let delayed_toc_entries = toc::entry_indices(&tree);
        DelayedTree::Parsed {
            tree: Box::new(tree),
            delayed_toc_entries,
            errors,
            wikidot_typography: settings.layout.legacy(),
        }
    };
    Ok(DelayedSyntaxTree {
        tree,
        schema,
        expected_occurrences,
        layout: settings.layout,
    })
}

fn parse_tree<'t>(
    input: &'t DelayedInput<'t>,
    page_info: &'t PageInfo<'t>,
    settings: &'t WikitextSettings,
) -> (SyntaxTree<'t>, Vec<ParseError>) {
    let (mut tree, errors) = parse(input.tokenization(), page_info, settings).into();
    if settings.list_pages_inline {
        let elements = std::mem::take(&mut tree.elements);
        tree.elements = elements
            .into_iter()
            .flat_map(|element| match element {
                Element::Container(container)
                    if container.ctype() == crate::tree::ContainerType::Paragraph =>
                {
                    (*container).into()
                }
                element => vec![element],
            })
            .collect();
    }
    (tree, errors)
}

fn resolve_elements(
    elements: &mut Vec<Element<'static>>,
    bindings: &BTreeMap<SlotId, GeneratedValue<'_>>,
    resolved_occurrences: &mut usize,
) -> Result<(), DelayedError> {
    let mut resolved = Vec::with_capacity(elements.len());
    let element_count = elements.len();
    for (index, mut element) in elements.drain(..).enumerate() {
        crate::work::record_work(1);
        check_budget()?;
        match &mut element {
            Element::Delayed(delayed) => {
                *resolved_occurrences += delayed.occurrence_count();
                let trim_preceding_line_end_space = delayed
                    .active_tag_links_are_empty(bindings)
                    && index + 1 == element_count;
                let replacement = resolve_delayed(delayed, bindings)?;
                charge_generated(replacement.len())?;
                if trim_preceding_line_end_space && replacement.is_empty() {
                    trim_trailing_ascii_space(&mut resolved);
                }
                resolved.extend(replacement);
                continue;
            }
            Element::Container(container) => {
                let contained_delayed = elements_contain_delayed(container.elements());
                resolve_elements(
                    container.elements_mut(),
                    bindings,
                    resolved_occurrences,
                )?;
                if contained_delayed
                    && container.ctype() == crate::tree::ContainerType::Paragraph
                    && container.elements().is_empty()
                {
                    continue;
                }
            }
            Element::Table(table) => {
                for row in &mut table.rows {
                    for cell in &mut row.cells {
                        resolve_elements(
                            &mut cell.elements,
                            bindings,
                            resolved_occurrences,
                        )?;
                    }
                }
            }
            Element::TabView(tabs) => {
                for item in tabs {
                    resolve_elements(
                        item.elements_mut(),
                        bindings,
                        resolved_occurrences,
                    )?;
                }
            }
            Element::List { items, .. } => {
                for item in items.iter_mut() {
                    match item {
                        ListItem::Elements { elements, .. } => {
                            resolve_elements(elements, bindings, resolved_occurrences)?;
                        }
                        ListItem::SubList { element } => {
                            let placeholder = Element::Text(Cow::Borrowed(""));
                            let mut nested =
                                vec![std::mem::replace(element.as_mut(), placeholder)];
                            resolve_elements(
                                &mut nested,
                                bindings,
                                resolved_occurrences,
                            )?;
                            if nested.len() != 1 {
                                return Err(DelayedError::UnresolvedGeneratedOwner);
                            }
                            **element = nested.pop().expect("one nested list");
                        }
                    }
                }
            }
            Element::DefinitionList(items) => {
                for item in items {
                    resolve_elements(
                        &mut item.key_elements,
                        bindings,
                        resolved_occurrences,
                    )?;
                    resolve_elements(
                        &mut item.value_elements,
                        bindings,
                        resolved_occurrences,
                    )?;
                }
            }
            Element::Anchor { elements, .. } => {
                resolve_elements(elements, bindings, resolved_occurrences)?;
            }
            Element::Color(color) => {
                let ColorElement { elements, .. } = color.as_mut();
                resolve_elements(elements, bindings, resolved_occurrences)?;
            }
            Element::Collapsible(collapsible) => {
                resolve_elements(
                    &mut collapsible.elements,
                    bindings,
                    resolved_occurrences,
                )?;
            }
            Element::Include(include) => {
                resolve_elements(&mut include.elements, bindings, resolved_occurrences)?;
            }
            Element::WikidotBlockFrame(frame) => {
                resolve_elements(&mut frame.children, bindings, resolved_occurrences)?;
            }
            Element::Partial(partial) => match partial {
                PartialElement::ListItem(ListItem::Elements { elements, .. }) => {
                    resolve_elements(elements, bindings, resolved_occurrences)?;
                }
                PartialElement::ListItem(ListItem::SubList { element }) => {
                    let placeholder = Element::Text(Cow::Borrowed(""));
                    let mut nested =
                        vec![std::mem::replace(element.as_mut(), placeholder)];
                    resolve_elements(&mut nested, bindings, resolved_occurrences)?;
                    if nested.len() != 1 {
                        return Err(DelayedError::UnresolvedGeneratedOwner);
                    }
                    **element = nested.pop().expect("one nested partial list");
                }
                PartialElement::TableRow(row) => {
                    for cell in &mut row.cells {
                        resolve_elements(
                            &mut cell.elements,
                            bindings,
                            resolved_occurrences,
                        )?;
                    }
                }
                PartialElement::TableCell(cell) => {
                    resolve_elements(&mut cell.elements, bindings, resolved_occurrences)?;
                }
                PartialElement::WikidotFoster(elements) => {
                    resolve_elements(elements, bindings, resolved_occurrences)?;
                }
                PartialElement::WikidotCollapsibleTail(elements) => {
                    resolve_elements(elements, bindings, resolved_occurrences)?;
                }
                PartialElement::WikidotCollapsibleHeadingEnd => {}
                PartialElement::Tab(tab) => {
                    resolve_elements(&mut tab.elements, bindings, resolved_occurrences)?;
                }
                PartialElement::RubyText(text) => {
                    resolve_elements(&mut text.elements, bindings, resolved_occurrences)?;
                }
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
        resolved.push(element);
    }
    *elements = resolved;
    Ok(())
}

pub(crate) fn trim_trailing_ascii_space(elements: &mut Vec<Element<'_>>) {
    let Some(Element::Text(text)) = elements.last_mut() else {
        return;
    };
    let trimmed_len = text.trim_end_matches([' ', '\t']).len();
    if trimmed_len == text.len() {
        return;
    }
    text.to_mut().truncate(trimmed_len);
    if text.is_empty() {
        elements.pop();
    }
}

pub(crate) fn elements_contain_delayed(elements: &[Element<'_>]) -> bool {
    elements.iter().any(element_contains_delayed)
}

fn element_contains_delayed(element: &Element<'_>) -> bool {
    match element {
        Element::Delayed(_) => true,
        Element::LiteralText(_) => false,
        Element::Container(container) => elements_contain_delayed(container.elements()),
        Element::Table(table) => table.rows.iter().any(|row| {
            row.cells
                .iter()
                .any(|cell| elements_contain_delayed(&cell.elements))
        }),
        Element::TabView(tabs) => tabs
            .iter()
            .any(|item| elements_contain_delayed(item.elements())),
        Element::List { items, .. } => items.iter().any(|item| match item {
            ListItem::Elements { elements, .. } => elements_contain_delayed(elements),
            ListItem::SubList { element } => element_contains_delayed(element),
        }),
        Element::DefinitionList(items) => items.iter().any(|item| {
            elements_contain_delayed(&item.key_elements)
                || elements_contain_delayed(&item.value_elements)
        }),
        Element::Anchor { elements, .. } => elements_contain_delayed(elements),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            elements_contain_delayed(elements)
        }
        Element::Collapsible(collapsible) => {
            elements_contain_delayed(&collapsible.elements)
        }
        Element::Include(include) => elements_contain_delayed(&include.elements),
        Element::WikidotBlockFrame(frame) => elements_contain_delayed(&frame.children),
        Element::Partial(partial) => match partial {
            PartialElement::ListItem(ListItem::Elements { elements, .. }) => {
                elements_contain_delayed(elements)
            }
            PartialElement::ListItem(ListItem::SubList { element }) => {
                element_contains_delayed(element)
            }
            PartialElement::TableRow(row) => row
                .cells
                .iter()
                .any(|cell| elements_contain_delayed(&cell.elements)),
            PartialElement::TableCell(cell) => elements_contain_delayed(&cell.elements),
            PartialElement::WikidotFoster(elements) => elements_contain_delayed(elements),
            PartialElement::WikidotCollapsibleTail(elements) => {
                elements_contain_delayed(elements)
            }
            PartialElement::WikidotCollapsibleHeadingEnd => false,
            PartialElement::Tab(tab) => elements_contain_delayed(&tab.elements),
            PartialElement::RubyText(text) => elements_contain_delayed(&text.elements),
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
            | PartialElement::WikidotEquationNumber(..) => false,
        },
        Element::Module(_)
        | Element::ContentSeparator
        | Element::Text(_)
        | Element::Raw(_)
        | Element::AngleRaw(_)
        | Element::Form(_)
        | Element::Variable(_)
        | Element::Email(_)
        | Element::EmailDescribed { .. }
        | Element::AnchorName(_)
        | Element::Link { .. }
        | Element::FileLink { .. }
        | Element::Image { .. }
        | Element::Audio { .. }
        | Element::Video { .. }
        | Element::StandaloneButton(_)
        | Element::SocialButtons(_)
        | Element::EmbedVideo(_)
        | Element::Gallery(_)
        | Element::RadioButton { .. }
        | Element::CheckBox { .. }
        | Element::TableOfContents { .. }
        | Element::Footnote(_)
        | Element::FootnoteBlock { .. }
        | Element::BibliographyCite { .. }
        | Element::BibliographyBlock { .. }
        | Element::User { .. }
        | Element::Date { .. }
        | Element::Code(_)
        | Element::Math { .. }
        | Element::MathInline { .. }
        | Element::EquationReference(_)
        | Element::Embed(_)
        | Element::Html { .. }
        | Element::Iframe { .. }
        | Element::Style(_)
        | Element::LineBreak
        | Element::LineBreaks(_)
        | Element::ClearFloat(_)
        | Element::HorizontalRule => false,
    }
}

fn resolve_delayed(
    delayed: &DelayedElement<'_>,
    bindings: &BTreeMap<SlotId, GeneratedValue<'_>>,
) -> Result<Vec<Element<'static>>, DelayedError> {
    crate::work::record_work(1);
    check_budget()?;
    match &delayed.node {
        DelayedNode::Active { id, kind } => resolve_active(*id, *kind, bindings),
        DelayedNode::Conditional(_)
        | DelayedNode::ParserFunction(_)
        | DelayedNode::Suppressed { .. } => Err(DelayedError::UnresolvedGeneratedOwner),
        DelayedNode::TypographyBoundary
        | DelayedNode::DiscardedControlBoundary
        | DelayedNode::WikidotDiscardedControlBeforeFootnote
        | DelayedNode::WikidotLineLeadingSpace => {
            Err(DelayedError::UnresolvedGeneratedOwner)
        }
        DelayedNode::RuntimeText(text) => {
            charge_generated(text.len())?;
            Ok(vec![Element::Text(Cow::Owned(text.to_string()))])
        }
        DelayedNode::Raw { atoms } => {
            let mut raw = String::new();
            for atom in atoms {
                match atom {
                    RecoveryAtom::Source(source) => {
                        charge_generated(source.len())?;
                        raw.push_str(source);
                    }
                    RecoveryAtom::LegacySource { id, kind } => {
                        raw.push_str(&legacy_source(*id, *kind, bindings)?);
                    }
                    RecoveryAtom::Active { .. } | RecoveryAtom::LineBreak => {
                        return Err(DelayedError::BindingSchemaMismatch);
                    }
                }
            }
            Ok(vec![Element::Raw(Cow::Owned(raw))])
        }
        DelayedNode::Shell { atoms } => {
            let mut output = Vec::with_capacity(atoms.len());
            for atom in atoms {
                match atom {
                    RecoveryAtom::Source(source) => {
                        charge_generated(source.len())?;
                        output.push(Element::Text(Cow::Owned(source.to_string())));
                    }
                    RecoveryAtom::Active { id, kind } => {
                        output.extend(resolve_active(*id, *kind, bindings)?);
                    }
                    RecoveryAtom::LineBreak => output.push(Element::LineBreak),
                    RecoveryAtom::LegacySource { .. } => {
                        return Err(DelayedError::BindingSchemaMismatch);
                    }
                }
            }
            Ok(output)
        }
        DelayedNode::PageConditionalRecovery { id, false_branch } => {
            let Some(GeneratedValue::PageLink { page, .. }) = bindings.get(id) else {
                return Err(DelayedError::BindingSchemaMismatch);
            };
            let target_len = legacy_page_target_len(page)?;
            let body_len = checked_gen_add(target_len, false_branch.len())?;
            let total = checked_gen_add(body_len, "[[[ | ]]]".len())?;
            charge_generated(total)?;
            Ok(vec![Element::Text(Cow::Owned(format!(
                "[[[{}] | {}]]",
                legacy_page_target(page),
                false_branch,
            )))])
        }
        DelayedNode::TagExternalLabel { id, url } => {
            let Some(GeneratedValue::TagLinks { tags, separator }) = bindings.get(id)
            else {
                return Err(DelayedError::BindingSchemaMismatch);
            };
            let Some((first, remaining)) = tags.split_first() else {
                charge_generated(url.len())?;
                return Ok(vec![Element::Link {
                    ltype: LinkType::Direct,
                    link: Box::new(LinkLocation::Url(Cow::Owned(url.to_string()))),
                    label: Box::new(LinkLabel::Text(Cow::Borrowed(""))),
                    target: None,
                }]);
            };

            let first_len = checked_gen_add(legacy_tag_source_len(first)?, url.len())?;
            charge_generated(first_len)?;
            let first = legacy_tag_source(first);
            let label = first.strip_suffix(']').unwrap_or(&first).to_owned();
            let trailing = if remaining.is_empty() {
                "]".to_owned()
            } else {
                charge_tag_sources(remaining, separator, 1)?;
                let remaining = remaining
                    .iter()
                    .map(legacy_tag_source)
                    .collect::<Vec<_>>()
                    .join(separator);
                format!("{separator}{remaining}]")
            };
            Ok(vec![
                Element::Link {
                    ltype: LinkType::Direct,
                    link: Box::new(LinkLocation::Url(Cow::Owned(url.to_string()))),
                    label: Box::new(LinkLabel::Text(Cow::Owned(label))),
                    target: None,
                },
                Element::Text(Cow::Owned(trailing)),
            ])
        }
        DelayedNode::TagImage(image) => {
            let mut generated =
                legacy_source(image.id, GeneratedKind::TagLinks, bindings)?;
            charge_generated(image.suffix.len())?;
            generated.push_str(&image.suffix);
            let mut attributes = image.attributes.to_owned();
            let link = match image.attribute {
                GeneratedImageAttribute::Alt => {
                    attributes.insert("alt", Cow::Owned(generated));
                    image.link.as_ref().map(LinkLocation::to_owned)
                }
                GeneratedImageAttribute::Link => {
                    let spaces = generated.bytes().filter(|&b| b == b' ').count();
                    let extra = checked_gen_mul(spaces, 2)?;
                    let total =
                        checked_gen_add(checked_gen_add(generated.len(), 1)?, extra)?;
                    charge_generated(total)?;
                    Some(LinkLocation::Url(Cow::Owned(format!(
                        "/{}",
                        generated.replace(' ', "%20"),
                    ))))
                }
            };
            Ok(vec![Element::Image(Box::new(ImageElement {
                source: image.source.to_owned(),
                link,
                alignment: image.alignment,
                attributes,
                target: image.target,
            }))])
        }
    }
}

pub(crate) fn resolve_static_suppressions(
    elements: &mut Vec<Element<'_>>,
    apply_typography: bool,
) {
    seam::resolve_static_suppressions(elements, apply_typography);
}

fn resolve_bound_suppressions(
    elements: &mut Vec<Element<'static>>,
    bindings: &BTreeMap<SlotId, GeneratedValue<'_>>,
    resolved_occurrences: &mut usize,
    apply_typography: bool,
) -> Result<(), DelayedError> {
    crate::work::record_work(elements.len());
    check_budget()?;
    seam::resolve_bound_suppressions(
        elements,
        bindings,
        resolved_occurrences,
        apply_typography,
    )?;
    check_budget()
}

fn append_shell_source<'t>(atoms: &mut Vec<RecoveryAtom<'t>>, mut source: &'t str) {
    while let Some(newline) = source.find('\n') {
        let has_carriage_return = newline
            .checked_sub(1)
            .and_then(|index| source.as_bytes().get(index))
            == Some(&b'\r');
        let text_end = newline.saturating_sub(usize::from(has_carriage_return));
        if text_end > 0 {
            atoms.push(RecoveryAtom::Source(decode_semicolon_entities(
                &source[..text_end],
            )));
        }
        atoms.push(RecoveryAtom::LineBreak);
        source = &source[newline + 1..];
    }
    if !source.is_empty() {
        atoms.push(RecoveryAtom::Source(decode_semicolon_entities(source)));
    }
}

fn owned_recovery_atoms(atoms: &[RecoveryAtom<'_>]) -> Box<[RecoveryAtom<'static>]> {
    atoms
        .iter()
        .map(|atom| match atom {
            RecoveryAtom::Source(source) => {
                RecoveryAtom::Source(Cow::Owned(source.to_string()))
            }
            RecoveryAtom::LegacySource { id, kind } => RecoveryAtom::LegacySource {
                id: *id,
                kind: *kind,
            },
            RecoveryAtom::Active { id, kind } => RecoveryAtom::Active {
                id: *id,
                kind: *kind,
            },
            RecoveryAtom::LineBreak => RecoveryAtom::LineBreak,
        })
        .collect::<Vec<_>>()
        .into_boxed_slice()
}

fn resolve_active(
    id: SlotId,
    kind: GeneratedKind,
    bindings: &BTreeMap<SlotId, GeneratedValue<'_>>,
) -> Result<Vec<Element<'static>>, DelayedError> {
    let value = bindings
        .get(&id)
        .filter(|value| value.kind() == kind)
        .ok_or(DelayedError::BindingSchemaMismatch)?;
    match value {
        GeneratedValue::PageLink { page, label } => {
            let mut total = checked_gen_add(
                page.page.len(),
                page.site.as_ref().map_or(0, String::len),
            )?;
            total = checked_gen_add(total, page.extra.as_ref().map_or(0, String::len))?;
            total = checked_gen_add(total, label.len())?;
            charge_generated(total)?;
            Ok(vec![Element::Link {
                ltype: LinkType::Page,
                link: Box::new(LinkLocation::Page(page.clone())),
                label: Box::new(LinkLabel::Text(Cow::Owned(label.to_string()))),
                target: None,
            }])
        }
        GeneratedValue::TagLinks { tags, separator } => {
            let mut output = Vec::new();
            for (index, tag) in tags.iter().enumerate() {
                if index > 0 {
                    charge_generated(separator.len())?;
                    output.push(Element::Text(Cow::Owned(separator.to_string())));
                }
                let tag_bytes = checked_gen_mul(tag.tag.len(), 2)?;
                let total = checked_gen_add("system:page-tags/tag/".len(), tag_bytes)?;
                charge_generated(total)?;
                output.push(Element::Link {
                    ltype: LinkType::Page,
                    link: Box::new(LinkLocation::Page(PageRef::page_only(format!(
                        "system:page-tags/tag/{}",
                        tag.tag
                    )))),
                    label: Box::new(LinkLabel::Text(Cow::Owned(tag.tag.to_string()))),
                    target: None,
                });
            }
            Ok(output)
        }
    }
}

fn legacy_source(
    id: SlotId,
    kind: GeneratedKind,
    bindings: &BTreeMap<SlotId, GeneratedValue<'_>>,
) -> Result<String, DelayedError> {
    let value = bindings
        .get(&id)
        .filter(|value| value.kind() == kind)
        .ok_or(DelayedError::BindingSchemaMismatch)?;
    match value {
        GeneratedValue::PageLink { page, label } => {
            let target_len = legacy_page_target_len(page)?;
            let label_len = label.len();
            let body_len = checked_gen_add(target_len, label_len)?;
            let total = checked_gen_add(body_len, "[[[ | ]]]".len())?;
            charge_generated(total)?;
            Ok(format!(
                "[[[{} | {}]]]",
                legacy_page_target(page),
                label.replace(['[', ']'], ""),
            ))
        }
        GeneratedValue::TagLinks { tags, separator } => {
            charge_tag_sources(tags, separator, 0)?;
            Ok(tags
                .iter()
                .map(legacy_tag_source)
                .collect::<Vec<_>>()
                .join(separator))
        }
    }
}

fn legacy_page_target_len(page: &PageRef) -> Result<usize, DelayedError> {
    let site_len = match page.site() {
        Some(site) => checked_gen_add(site.len(), 2)?,
        None => 0,
    };
    let with_page = checked_gen_add(site_len, page.page().len())?;
    checked_gen_add(with_page, page.extra().map_or(0, str::len))
}

fn charge_tag_sources(
    tags: &[ResolvedTagRef<'_>],
    separator: &str,
    extra_separators: usize,
) -> Result<(), DelayedError> {
    let mut total = 0usize;
    for tag in tags {
        total = checked_gen_add(total, legacy_tag_source_len(tag)?)?;
    }
    let sep_count = if extra_separators > 0 {
        checked_gen_add(tags.len().saturating_sub(1), extra_separators)?
    } else {
        tags.len().saturating_sub(1)
    };
    let sep_total = checked_gen_mul(separator.len(), sep_count)?;
    total = checked_gen_add(total, sep_total)?;
    if extra_separators > 0 {
        total = checked_gen_add(total, 1)?;
    }
    charge_generated(total)
}

fn legacy_page_target(page: &PageRef) -> String {
    let mut target = String::new();
    if let Some(site) = page.site() {
        target.push(':');
        target.push_str(site);
        target.push(':');
    }
    target.push_str(page.page());
    if let Some(extra) = page.extra() {
        target.push_str(extra);
    }
    target
}

fn legacy_tag_source_len(tag: &ResolvedTagRef<'_>) -> Result<usize, DelayedError> {
    checked_gen_add(
        "[/system:page-tags/tag/ ]".len(),
        checked_gen_mul(tag.tag.len(), 2)?,
    )
}

fn legacy_tag_source(tag: &ResolvedTagRef<'_>) -> String {
    let tag = tag.tag.replace(['[', ']'], "");
    format!("[/system:page-tags/tag/{tag} {tag}]")
}

#[cfg(test)]
mod targeted_delayed_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        AttributeMap, DefinitionListItem, Element, IncludeElement, ListItem, ListType,
        PartialElement, RubyText, SyntaxTree, Tab, Table, TableCell, TableRow, TableType,
        WikidotBlockFrameElement,
    };
    use std::num::NonZeroUsize;

    fn generated(
        id: u32,
        occurrence: u32,
        kind: GeneratedKind,
        range: Range<usize>,
    ) -> GeneratedInput {
        GeneratedInput {
            source_range: range,
            id: SlotId::new(id),
            kind,
            occurrence,
        }
    }

    fn list(items: Vec<ListItem<'static>>) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            items: Box::new(items),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }
    }

    fn table() -> Element<'static> {
        Element::Table(Box::new(Table {
            table_type: TableType::Simple,
            attributes: AttributeMap::new(),
            rows: vec![TableRow {
                attributes: AttributeMap::new(),
                cells: vec![TableCell {
                    header: false,
                    column_span: std::num::NonZeroU32::new(1).unwrap(),
                    align: None,
                    attributes: AttributeMap::new(),
                    elements: Vec::new(),
                }],
            }],
        }))
    }

    fn all_shape_elements() -> Vec<Element<'static>> {
        let cell = TableCell {
            header: false,
            column_span: std::num::NonZeroU32::new(1).unwrap(),
            align: None,
            attributes: AttributeMap::new(),
            elements: Vec::new(),
        };
        vec![
            table(),
            Element::DefinitionList(vec![DefinitionListItem {
                key_string: Cow::Borrowed("k"),
                key_elements: Vec::new(),
                value_elements: Vec::new(),
            }]),
            Element::Include(Box::new(IncludeElement {
                paragraph_safe: true,
                variables: crate::tree::VariableMap::new(),
                location: crate::data::PageRef::page_only("x"),
                elements: Vec::new(),
            })),
            Element::WikidotBlockFrame(Box::new(WikidotBlockFrameElement {
                attributes: AttributeMap::new(),
                children: Vec::new(),
                collapsible_link: None,
                omit_close: false,
                outer_close_eof: false,
            })),
            list(vec![ListItem::SubList {
                element: Box::new(Element::Text(Cow::Borrowed("x"))),
            }]),
            Element::Partial(PartialElement::ListItem(ListItem::Elements {
                elements: Box::new(Vec::new()),
                attributes: AttributeMap::new(),
            })),
            Element::Partial(PartialElement::ListItem(ListItem::SubList {
                element: Box::new(Element::Text(Cow::Borrowed("x"))),
            })),
            Element::Partial(PartialElement::TableRow(Box::new(TableRow {
                attributes: AttributeMap::new(),
                cells: vec![cell.clone()],
            }))),
            Element::Partial(PartialElement::TableCell(Box::new(cell))),
            Element::Partial(PartialElement::WikidotFoster(Box::new(Vec::new()))),
            Element::Partial(PartialElement::WikidotCollapsibleTail(
                Box::new(Vec::new()),
            )),
            Element::Partial(PartialElement::WikidotCollapsibleHeadingEnd),
            Element::Partial(PartialElement::Tab(Box::new(Tab {
                label: Cow::Borrowed("tab"),
                elements: Vec::new(),
                wikidot_label_spans: Vec::new(),
                wikidot_row_cut: None,
            }))),
            Element::Partial(PartialElement::RubyText(Box::new(RubyText {
                attributes: AttributeMap::new(),
                elements: Vec::new(),
            }))),
            Element::Partial(PartialElement::WikidotEquationNumber(
                NonZeroUsize::new(1).unwrap(),
                Box::new(Vec::new()),
            )),
        ]
    }

    #[test]
    fn delayed_input_and_binding_validation_edges() {
        assert!(matches!(
            DelayedInput::new("x", Vec::new()),
            Err(DelayedError::InvalidSegments)
        ));
        assert!(matches!(
            DelayedInput::new("ab", vec![InputSegment::text(1..2, TextOrigin::Authored)],),
            Err(DelayedError::InvalidSegments)
        ));
        let duplicate_occurrence = vec![
            InputSegment::generated(generated(1, 0, GeneratedKind::PageLink, 0..1)),
            InputSegment::generated(generated(1, 0, GeneratedKind::PageLink, 1..2)),
        ];
        assert!(matches!(
            DelayedInput::new("ab", duplicate_occurrence),
            Err(DelayedError::InvalidSegments)
        ));
        let empty_range = vec![InputSegment::generated(generated(
            1,
            0,
            GeneratedKind::PageLink,
            0..0,
        ))];
        assert!(matches!(
            DelayedInput::new("", empty_range),
            Err(DelayedError::InvalidSegments)
        ));
        assert!(matches!(
            DelayedInput::new(
                "abc",
                vec![InputSegment::text(0..2, TextOrigin::Authored)],
            ),
            Err(DelayedError::InvalidSegments)
        ));
        let conflicting_kind = vec![
            InputSegment::generated(generated(1, 0, GeneratedKind::PageLink, 0..1)),
            InputSegment::generated(generated(1, 1, GeneratedKind::TagLinks, 1..2)),
        ];
        let input = DelayedInput::new("ab", conflicting_kind).unwrap();
        let page = PageInfo::dummy();
        let list_settings =
            WikitextSettings::from_mode(WikitextMode::List, Layout::Wikijump);
        let page_settings =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        assert!(matches!(
            parse_delayed_list(&input, &page, &page_settings),
            Err(DelayedError::WrongMode)
        ));
        assert!(matches!(
            parse_delayed_list(&input, &page, &list_settings),
            Err(DelayedError::InvalidSegments)
        ));

        let duplicate = SlotBindings::new(vec![
            (
                SlotId::new(1),
                GeneratedValue::PageLink {
                    page: crate::data::PageRef::page_only("x"),
                    label: Cow::Borrowed("x"),
                },
            ),
            (
                SlotId::new(1),
                GeneratedValue::PageLink {
                    page: crate::data::PageRef::page_only("y"),
                    label: Cow::Borrowed("y"),
                },
            ),
        ]);
        assert!(matches!(duplicate, Err(DelayedError::DuplicateBinding)));

        let tree = DelayedSyntaxTree {
            tree: DelayedTree::Parsed {
                tree: Box::default(),
                delayed_toc_entries: Vec::new(),
                errors: Vec::new(),
                wikidot_typography: false,
            },
            schema: BTreeMap::from([(SlotId::new(1), GeneratedKind::PageLink)]),
            expected_occurrences: 1,
            layout: Layout::Wikijump,
        };
        let wrong_id = SlotBindings::new(vec![(
            SlotId::new(2),
            GeneratedValue::PageLink {
                page: crate::data::PageRef::page_only("x"),
                label: Cow::Borrowed("x"),
            },
        )])
        .unwrap();
        assert!(matches!(
            tree.bind(&wrong_id),
            Err(DelayedError::BindingSchemaMismatch)
        ));
        assert_eq!(DelayedError::InvalidSegments.to_string(), "InvalidSegments");
    }

    #[test]
    fn delayed_element_helpers_and_resolution_cover_all_shapes() {
        let generated = generated(1, 0, GeneratedKind::PageLink, 2..3);
        let raw = DelayedElement::raw("abcd", 1..4, std::slice::from_ref(&generated));
        let _ = raw.to_owned();
        let suppressed = DelayedElement::suppressed(std::slice::from_ref(&generated));
        assert_eq!(suppressed.occurrence_count(), 1);
        assert_eq!(DelayedElement::runtime_text("x").occurrence_count(), 0);
        let _ = DelayedElement::discarded_control_boundary().to_owned();
        let _ = DelayedElement::wikidot_discarded_control_before_footnote().to_owned();

        let bindings = BTreeMap::new();
        assert!(matches!(
            resolve_delayed(&suppressed, &bindings),
            Err(DelayedError::UnresolvedGeneratedOwner)
        ));
        assert!(matches!(
            resolve_delayed(&DelayedElement::typography_boundary(), &bindings),
            Err(DelayedError::UnresolvedGeneratedOwner)
        ));
        assert!(resolve_delayed(&DelayedElement::runtime_text("x"), &bindings).is_ok());
        let raw_active = DelayedElement {
            node: DelayedNode::Raw {
                atoms: Box::new([RecoveryAtom::Active {
                    id: SlotId::new(1),
                    kind: GeneratedKind::PageLink,
                }]),
            },
        };
        assert!(matches!(
            resolve_delayed(&raw_active, &bindings),
            Err(DelayedError::BindingSchemaMismatch)
        ));
        let shell_legacy = DelayedElement {
            node: DelayedNode::Shell {
                atoms: Box::new([RecoveryAtom::LegacySource {
                    id: SlotId::new(1),
                    kind: GeneratedKind::PageLink,
                }]),
            },
        };
        assert!(matches!(
            resolve_delayed(&shell_legacy, &bindings),
            Err(DelayedError::BindingSchemaMismatch)
        ));
        assert!(matches!(
            resolve_delayed(
                &DelayedElement::page_conditional_recovery(SlotId::new(1), "x"),
                &bindings,
            ),
            Err(DelayedError::BindingSchemaMismatch)
        ));
        assert!(matches!(
            resolve_delayed(
                &DelayedElement::tag_external_label(
                    SlotId::new(1),
                    Cow::Borrowed("https://x")
                ),
                &bindings,
            ),
            Err(DelayedError::BindingSchemaMismatch)
        ));
        let label = DelayedElement::tag_external_label(
            SlotId::new(2),
            Cow::Borrowed("https://x"),
        );
        let tags = GeneratedValue::TagLinks {
            tags: Cow::Owned(vec![
                ResolvedTagRef {
                    tag: Cow::Borrowed("a"),
                },
                ResolvedTagRef {
                    tag: Cow::Borrowed("b"),
                },
            ]),
            separator: Cow::Borrowed(","),
        };
        let tags_bindings = BTreeMap::from([(SlotId::new(2), tags)]);
        assert!(resolve_delayed(&label, &tags_bindings).is_ok());
        assert!(
            resolve_active(SlotId::new(2), GeneratedKind::TagLinks, &tags_bindings,)
                .is_ok()
        );

        let mut elements = all_shape_elements();
        let mut resolved = 0usize;
        resolve_elements(&mut elements, &bindings, &mut resolved).unwrap();
        let mut shapes = all_shape_elements();
        resolve_elements(&mut shapes, &bindings, &mut resolved).unwrap();
        let check_elements = vec![
            Element::Include(Box::new(IncludeElement {
                paragraph_safe: true,
                variables: crate::tree::VariableMap::new(),
                location: crate::data::PageRef::page_only("x"),
                elements: vec![Element::Delayed(DelayedElement::runtime_text("x"))],
            })),
            Element::WikidotBlockFrame(Box::new(WikidotBlockFrameElement {
                attributes: AttributeMap::new(),
                children: vec![Element::Delayed(DelayedElement::runtime_text("x"))],
                collapsible_link: None,
                omit_close: false,
                outer_close_eof: false,
            })),
            Element::Partial(PartialElement::ListItem(ListItem::SubList {
                element: Box::new(Element::Delayed(DelayedElement::runtime_text("x"))),
            })),
            Element::Partial(PartialElement::RubyText(Box::new(RubyText {
                attributes: AttributeMap::new(),
                elements: vec![Element::Delayed(DelayedElement::runtime_text("x"))],
            }))),
        ];
        assert!(elements_contain_delayed(&check_elements));

        let bound = bind_delayed_tree(
            SyntaxTree::default(),
            &SlotBindings::empty(),
            1,
            false,
            Layout::Wikijump,
            Vec::new(),
        );
        assert!(matches!(bound, Err(DelayedError::UnresolvedGeneratedOwner)));
        #[cfg(feature = "html")]
        {
            let bound = BoundDelayedSyntaxTree {
                tree: SyntaxTree {
                    elements: vec![Element::Text(Cow::Borrowed("resolved"))],
                    ..SyntaxTree::default()
                },
                delayed_toc_entries: Vec::new(),
                layout: Layout::Wikijump,
            };
            let page = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
            let fragment = bound.render_html_with_user_info(
                &page,
                &settings,
                &crate::render::SHARED_HANDLE,
            );
            assert!(fragment.output.body.contains("resolved"));
        }
    }
}

#[cfg(test)]
mod targeted_delayed_core_tests {
    use super::*;
    use crate::tree::{
        AttributeMap, Container, ContainerType, Element, IncludeElement, ListItem,
        ListType, PartialElement, RubyText, WikidotBlockFrameElement,
    };

    fn tag_bindings() -> BTreeMap<SlotId, GeneratedValue<'static>> {
        BTreeMap::from([(
            SlotId::new(2),
            GeneratedValue::TagLinks {
                tags: Cow::Owned(vec![
                    ResolvedTagRef {
                        tag: Cow::Borrowed("a"),
                    },
                    ResolvedTagRef {
                        tag: Cow::Borrowed("b"),
                    },
                ]),
                separator: Cow::Borrowed(","),
            },
        )])
    }

    #[test]
    fn resolve_sublist_rejects_flattened_generated_owner() {
        let bindings = tag_bindings();
        let subtree = Element::Delayed(DelayedElement::active(
            SlotId::new(2),
            GeneratedKind::TagLinks,
        ));
        let mut elements = vec![Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::SubList {
                element: Box::new(subtree),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }];
        let mut resolved = 0usize;
        assert!(matches!(
            resolve_elements(&mut elements, &bindings, &mut resolved),
            Err(DelayedError::UnresolvedGeneratedOwner)
        ));

        let partial_subtree = Element::Delayed(DelayedElement::active(
            SlotId::new(2),
            GeneratedKind::TagLinks,
        ));
        let mut elements = vec![Element::Partial(PartialElement::ListItem(
            ListItem::SubList {
                element: Box::new(partial_subtree),
            },
        ))];
        assert!(matches!(
            resolve_elements(&mut elements, &bindings, &mut resolved),
            Err(DelayedError::UnresolvedGeneratedOwner)
        ));
    }

    #[test]
    fn trim_trailing_ascii_space_pops_empty_text() {
        let mut elements = vec![Element::Text(Cow::Borrowed("   "))];
        trim_trailing_ascii_space(&mut elements);
        assert!(elements.is_empty());
        let mut elements = vec![Element::Text(Cow::Borrowed("a "))];
        trim_trailing_ascii_space(&mut elements);
        assert_eq!(elements.len(), 1);
    }

    #[test]
    fn elements_contain_delayed_covers_frame_partial_sublist_and_ruby() {
        let runtime = || DelayedElement::runtime_text("x");
        let frame = Element::WikidotBlockFrame(Box::new(WikidotBlockFrameElement {
            attributes: AttributeMap::new(),
            children: vec![Element::Delayed(runtime())],
            collapsible_link: None,
            omit_close: false,
            outer_close_eof: false,
        }));
        let sublist = Element::Partial(PartialElement::ListItem(ListItem::SubList {
            element: Box::new(Element::Delayed(runtime())),
        }));
        let ruby = Element::Partial(PartialElement::RubyText(Box::new(RubyText {
            attributes: AttributeMap::new(),
            elements: vec![Element::Delayed(runtime())],
        })));
        for element in [frame, sublist, ruby] {
            assert!(
                elements_contain_delayed(std::slice::from_ref(&element)),
                "{element:?}"
            );
        }
        let nested_include = Element::Include(Box::new(IncludeElement {
            paragraph_safe: true,
            variables: crate::tree::VariableMap::new(),
            location: crate::data::PageRef::page_only("x"),
            elements: vec![Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                vec![Element::Delayed(runtime())],
                AttributeMap::new(),
            )))],
        }));
        assert!(elements_contain_delayed(std::slice::from_ref(
            &nested_include
        )));
    }

    #[test]
    fn bound_list_row_exposes_gallery_resources() {
        let source = "[[gallery]]\n: row.png\n[[/gallery]]";
        let input = DelayedInput::new(
            source,
            vec![InputSegment::text(0..source.len(), TextOrigin::Authored)],
        )
        .unwrap();
        let page = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(
            WikitextMode::List,
            crate::layout::Layout::Wikidot,
        );
        let delayed = parse_delayed_list(&input, &page, &settings).unwrap();
        let bound = delayed
            .bind(&SlotBindings::new(Vec::new()).unwrap())
            .unwrap();
        let [gallery] = bound.galleries().try_into().unwrap();
        assert_eq!(gallery.source(), source);
        assert!(matches!(
            bound.resources().as_slice(),
            [crate::tree::ResourceRef::Gallery(resource)] if std::ptr::eq(*resource, gallery)
        ));
    }

    #[test]
    fn bound_list_row_exposes_authored_anchor_href() {
        let source =
            "[[a href=\"/local--files/p/a.png\"]]x[[/a]][[a name=\"mark\"]]y[[/a]]";
        let input = DelayedInput::new(
            source,
            vec![InputSegment::text(0..source.len(), TextOrigin::Authored)],
        )
        .unwrap();
        let page = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(
            WikitextMode::List,
            crate::layout::Layout::Wikidot,
        );
        let bound = parse_delayed_list(&input, &page, &settings)
            .unwrap()
            .bind(&SlotBindings::empty())
            .unwrap();
        assert!(matches!(
            bound.resources().as_slice(),
            [crate::tree::ResourceRef::AnchorHref(
                "/local--files/p/a.png"
            )]
        ));
    }

    #[cfg(feature = "html")]
    #[test]
    fn bound_delayed_tree_renders_modules_through_render_handle() {
        use crate::data::PageRef;
        use crate::render::{
            ModuleRenderContext, ModuleRenderOutcome, ModuleRenderer,
            ResourcePolicyResolver,
        };
        use crate::tree::{LinkLabel, LinkLocation, LinkType, Module};

        struct DelayedRateHandle;

        impl PageExistenceResolver for DelayedRateHandle {
            fn page_exists(&self, _site: &str, _page: &str) -> bool {
                true
            }
        }

        impl UserInfoResolver for DelayedRateHandle {
            fn user_info(&self, _name: &str) -> Option<crate::data::UserInfo<'static>> {
                None
            }
        }

        impl ResourcePolicyResolver for DelayedRateHandle {}

        impl ModuleRenderer for DelayedRateHandle {
            fn render_module(
                &self,
                module: &Module<'_>,
                ctx: &mut ModuleRenderContext<'_>,
            ) -> ModuleRenderOutcome {
                match module {
                    Module::Rate { .. } => ModuleRenderOutcome::Html(format!(
                        "<div class=\"delayed-rate\" data-id=\"{}\"></div>",
                        ctx.invocation_id().0
                    )),
                    _ => ModuleRenderOutcome::Unhandled,
                }
            }
        }

        let bound = BoundDelayedSyntaxTree {
            tree: SyntaxTree {
                elements: vec![
                    Element::Module(Box::new(Module::rate())),
                    Element::Module(Box::new(Module::Backlinks { page: None })),
                    Element::Link {
                        ltype: LinkType::Page,
                        link: Box::new(LinkLocation::Page(PageRef::page_only("exists"))),
                        label: Box::new(LinkLabel::Title(cow!("exists"))),
                        target: None,
                    },
                    Element::User {
                        name: Box::new(cow!("alice")),
                        show_avatar: false,
                    },
                ],
                ..SyntaxTree::default()
            },
            delayed_toc_entries: Vec::new(),
            layout: Layout::Wikidot,
        };
        assert_eq!(bound.module_invocations().len(), 2);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(
            WikitextMode::List,
            crate::layout::Layout::Wikidot,
        );
        let fragment =
            bound.render_html_with_handle(&page_info, &settings, &DelayedRateHandle);
        assert!(
            fragment
                .body()
                .contains(r#"<div class="delayed-rate" data-id="0"></div>"#),
        );
        assert!(fragment.body().contains("TODO: module Backlinks"));
    }

    #[cfg(feature = "html")]
    #[test]
    fn sealed_fragment_exposes_module_styles() {
        use crate::tree::Module;

        let bound = BoundDelayedSyntaxTree {
            tree: SyntaxTree {
                elements: vec![Element::Module(Box::new(Module::Css {
                    arguments: Vec::new(),
                    body: Cow::Borrowed(".sealed-fragment { color: red; }"),
                    is_scss: false,
                }))],
                ..SyntaxTree::default()
            },
            delayed_toc_entries: Vec::new(),
            layout: Layout::Wikidot,
        };
        let fragment = bound.render_html(
            &PageInfo::dummy(),
            &WikitextSettings::from_mode(WikitextMode::List, Layout::Wikidot),
        );
        assert_eq!(fragment.styles().len(), 1);
        assert!(fragment.styles()[0].contains(".sealed-fragment"));
    }

    #[test]
    fn checked_budget_arithmetic_and_projection_charges_reject_overflow() {
        assert_eq!(
            checked_add_units(usize::MAX, 1),
            Err(DelayedError::InputTooLarge)
        );
        assert_eq!(
            checked_gen_add(usize::MAX, 1),
            Err(DelayedError::WorkBudgetExceeded)
        );
        assert_eq!(
            checked_gen_mul(usize::MAX, 2),
            Err(DelayedError::WorkBudgetExceeded)
        );
        let tags = vec![ResolvedTagRef {
            tag: Cow::Borrowed("a b"),
        }];
        let mut bindings = BTreeMap::new();
        bindings.insert(
            SlotId::new(1),
            GeneratedValue::TagLinks {
                tags: Cow::Borrowed(&tags),
                separator: Cow::Borrowed(","),
            },
        );
        let image_link = DelayedElement {
            node: DelayedNode::TagImage(Box::new(DelayedTagImage {
                id: SlotId::new(1),
                suffix: Cow::Borrowed(" tail"),
                attribute: GeneratedImageAttribute::Link,
                source: crate::tree::ImageSource::Flickr {
                    photo_id: Cow::Borrowed("img.png"),
                },
                link: None,
                alignment: None,
                attributes: AttributeMap::new(),
                target: None,
            })),
        };
        let empty_url = DelayedElement {
            node: DelayedNode::TagExternalLabel {
                id: SlotId::new(1),
                url: Box::new(Cow::Borrowed("https://example.com")),
            },
        };
        let mut empty_bindings = BTreeMap::new();
        empty_bindings.insert(
            SlotId::new(1),
            GeneratedValue::TagLinks {
                tags: Cow::Borrowed(&[]),
                separator: Cow::Borrowed(","),
            },
        );
        assert_eq!(
            crate::work::with_limits(None, Some(2), || {
                resolve_delayed(&image_link, &bindings).map(|_| ())
            }),
            Err(crate::work::Exhaustion::WorkBudgetExceeded)
        );
        assert_eq!(
            crate::work::with_limits(None, Some(2), || {
                resolve_delayed(&empty_url, &empty_bindings).map(|_| ())
            }),
            Err(crate::work::Exhaustion::WorkBudgetExceeded)
        );
        let recovery = DelayedElement {
            node: DelayedNode::PageConditionalRecovery {
                id: SlotId::new(2),
                false_branch: Box::new(Cow::Borrowed("fallback-branch")),
            },
        };
        bindings.insert(
            SlotId::new(2),
            GeneratedValue::PageLink {
                page: crate::data::PageRef::page_only("target"),
                label: Cow::Borrowed("lbl"),
            },
        );
        assert_eq!(
            crate::work::with_limits(None, Some(5), || {
                resolve_delayed(&recovery, &bindings).map(|_| ())
            }),
            Err(crate::work::Exhaustion::WorkBudgetExceeded)
        );
        assert_eq!(
            crate::work::with_limits(None, Some(2), || {
                resolve_delayed(&DelayedElement::runtime_text("abcdef"), &bindings)
                    .map(|_| ())
            }),
            Err(crate::work::Exhaustion::WorkBudgetExceeded)
        );
    }
}
