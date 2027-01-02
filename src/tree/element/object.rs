/*
 * tree/element/object.rs
 *
 * ftml - Library to parse Wikidot text
 * Copyright (C) 2019-2026 Wikijump Team
 *
 * This program is free software: you can redistribute it and/or modify
 * it under the terms of the GNU Affero General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 *
 * This program is distributed in the hope that it will be useful,
 * but WITHOUT ANY WARRANTY; without even the implied warranty of
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
 * GNU Affero General Public License for more details.
 *
 * You should have received a copy of the GNU Affero General Public License
 * along with this program. If not, see <http://www.gnu.org/licenses/>.
 */

use crate::data::PageRef;
use crate::delayed::DelayedElement;
use crate::tree::clone::*;
use crate::tree::{
    Alignment, AnchorTarget, AttributeMap, BibliographyScopeWrapper, ClearFloat,
    CodeBlock, Container, DateItem, DefinitionListItem, Embed, EmbedVideo, FileSource,
    FloatAlignment, Gallery, HostFragmentPlacement, ImageSource, LinkLabel, LinkLocation,
    LinkType, ListItem, ListType, Module, PartialElement, SocialButtons,
    StandaloneButton, TabViewItem, Table, VariableMap,
};
use crate::tree::{
    element_requires_bounded_tree_stack, on_bounded_tree_stack, run_on_bounded_tree_stack,
};
use ref_map::*;
use std::borrow::Cow;
use std::num::NonZeroU32;

#[inline]
fn is_false(b: &bool) -> bool {
    !*b
}

/// One footnote reference in the syntax tree.
///
/// `broke_anchor` is set when this reference's own anchor is what closes an
/// open `[[a]]`. Live's tidy step pops the `<sup class="footnoteref">` along
/// with that outer anchor, so the reference that remains is a bare
/// `<a class="footnoteref">`. A later reference in the same run keeps the sup.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(from = "usize", into = "usize")]
pub struct FootnoteRef {
    pub index: usize,
    pub broke_anchor: bool,
    pub preserve_preceding_space: bool,
    pub drop_after_quote_close: bool,
}

impl FootnoteRef {
    pub fn new(index: usize) -> Self {
        Self {
            index,
            broke_anchor: false,
            preserve_preceding_space: false,
            drop_after_quote_close: false,
        }
    }
}

impl From<usize> for FootnoteRef {
    fn from(index: usize) -> Self {
        Self::new(index)
    }
}

impl From<FootnoteRef> for usize {
    fn from(reference: FootnoteRef) -> Self {
        reference.index
    }
}

fn usize_slice_is_empty(values: &[usize]) -> bool {
    values.is_empty()
}

fn boxed_vec_is_empty<T>(values: &[T]) -> bool {
    values.is_empty()
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub struct EmailDescriptionDetails {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claimed_placeholder: Option<u32>,
    #[serde(default, skip_serializing_if = "usize_slice_is_empty")]
    pub newline_placeholders: Box<[usize]>,
}

impl EmailDescriptionDetails {
    pub fn new(
        claimed_placeholder: Option<u32>,
        newline_placeholders: Vec<usize>,
    ) -> Box<Self> {
        Box::new(Self {
            claimed_placeholder,
            newline_placeholders: newline_placeholders.into_boxed_slice(),
        })
    }

    pub fn empty() -> Box<Self> {
        Self::new(None, Vec::new())
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "kebab-case", tag = "element", content = "data")]
#[allow(clippy::box_collection)]
pub enum Element<'t> {
    Container(Box<Container<'t>>),

    /// A Wikidot module being invoked, along with its arguments.
    ///
    /// These modules require some kind of processing by backend software,
    /// so are represented in module forum rather than as elements to be
    /// directly rendered.
    Module(Box<Module<'t>>),

    Text(Cow<'t, str>),

    /// Code-span body text, opaque to inline-format repair passes.
    LiteralText(Cow<'t, str>),

    /// Raw text.
    ///
    /// This should be formatted exactly as listed.
    /// For instance, spaces being rendered to HTML should
    /// produce a `&nbsp;`.
    Raw(Cow<'t, str>),

    /// Body text of a Wikidot angle-bracket raw span.
    AngleRaw(Cow<'t, str>),

    Form(Cow<'t, str>),

    /// A wikitext variable.
    ///
    /// During rendering, this will be replaced with its actual value,
    /// as appropriate to the context.
    Variable(Cow<'t, str>),

    /// An element indicating an email.
    ///
    /// Whether this should become a clickable href link or just text
    /// is up to the render implementation.
    Email(Cow<'t, str>),

    #[serde(rename_all = "kebab-case")]
    EmailDescribed {
        email: Box<Cow<'t, str>>,
        label: Box<Cow<'t, str>>,
        #[serde(flatten)]
        details: Box<EmailDescriptionDetails>,
    },

    #[serde(skip)]
    Delayed(DelayedElement<'t>),

    /// An authored physical-line content-section separator.
    ///
    /// This remains typed in every layout so runtime consumers can split
    /// sections without reparsing source. Only the Wikidot HTML renderer emits
    /// the legacy hidden div.
    ContentSeparator,

    Table(Box<Table<'t>>),

    TabView(Vec<TabViewItem<'t>>),

    StandaloneButton(Box<StandaloneButton<'t>>),

    SocialButtons(SocialButtons),

    EmbedVideo(Box<EmbedVideo<'t>>),

    Gallery(Box<Gallery<'t>>),

    /// An element representing an arbitrary anchor.
    ///
    /// This is distinct from link in that it maps to HTML `<a>`,
    /// and does not necessarily mean a link to some other URL.
    Anchor {
        target: Option<AnchorTarget>,
        attributes: AttributeMap<'t>,
        elements: Box<Vec<Element<'t>>>,
    },

    AnchorName(Cow<'t, str>),

    /// An element linking to a different page.
    ///
    /// The "label" field is an optional field denoting what the link should
    /// display.
    ///
    /// The "link" field is either a page reference (relative URL) or full URL.
    ///
    /// The "ltype" field tells what kind of link produced this element.
    Link {
        #[serde(rename = "type")]
        ltype: LinkType,
        link: Box<LinkLocation<'t>>,
        label: Box<LinkLabel<'t>>,
        target: Option<AnchorTarget>,
    },

    FileLink {
        file: Box<Cow<'t, str>>,
        label: Box<Cow<'t, str>>,
    },

    /// An element representing an image and its associated metadata.
    ///
    /// The "source" field is the link to the image itself.
    ///
    /// The "link" field is what the `<a>` points to, when the user clicks on the image.
    Image(Box<ImageElement<'t>>),

    Audio(Box<AudioElement<'t>>),

    Video(Box<VideoElement<'t>>),

    List {
        #[serde(rename = "type")]
        ltype: ListType,
        attributes: AttributeMap<'t>,
        items: Box<Vec<ListItem<'t>>>,
        #[serde(skip)]
        wikidot_explicit_block: bool,
        #[serde(skip)]
        wikidot_unclosed: bool,
        #[serde(skip)]
        wikidot_marker_head_spawn: bool,
    },

    DefinitionList(Vec<DefinitionListItem<'t>>),

    RadioButton {
        name: Box<Cow<'t, str>>,
        checked: bool,
        attributes: AttributeMap<'t>,
    },

    /// A checkbox.
    ///
    /// The "checked" field determines if the checkbox starts checked or not.
    CheckBox {
        checked: bool,
        attributes: AttributeMap<'t>,
    },

    Collapsible(Box<CollapsibleElement<'t>>),

    WikidotBlockFrame(Box<WikidotBlockFrameElement<'t>>),

    TableOfContents {
        attributes: AttributeMap<'t>,
        align: Option<Alignment>,
        /// Span/size scopes crossing a floated table of contents wrap its
        /// action bar and title in live Wikidot. Renderer-owned
        /// compatibility wrappers, not authored attributes.
        #[serde(default, skip_serializing_if = "boxed_vec_is_empty")]
        wikidot_label_spans: Box<Vec<AttributeMap<'t>>>,
    },

    /// A footnote reference.
    ///
    /// This specifies that a `[[footnote]]` was here, and that a clickable
    /// link to the footnote block should be added.
    ///
    /// The one-based index of the corresponding entry in the syntax tree's
    /// `footnotes` list. Keeping the index on the reference preserves global
    /// numbering when Wikidot suppresses an earlier body reference.
    ///
    /// Serialized as that index alone. `broke_anchor` is Wikidot placement
    /// state, not authored syntax, so a round trip of `tree.json` leaves it
    /// false. The Wikidot HTML render reads the in-memory flag.
    Footnote(FootnoteRef),

    /// A footnote block, containing all the footnotes from throughout the page.
    ///
    /// If a `[[footnoteblock]]` is not added somewhere in the content of the page,
    /// then it is automatically appended to the end of the syntax tree.
    FootnoteBlock {
        title: Option<Box<Cow<'t, str>>>,
        hide: bool,
        #[serde(skip)]
        wikidot_wrappers: Box<Vec<BibliographyScopeWrapper<'t>>>,
        #[serde(skip)]
        wikidot_inline_suffix: bool,
        #[serde(skip)]
        wikidot_inline_prefix: bool,
        #[serde(skip)]
        wikidot_tail_attached: bool,
        #[serde(skip)]
        wikidot_head_attached: bool,
    },

    /// A citation of a bibliography element, invoked via `((bibcite ...))`.
    ///
    /// The `brackets` field tells whether the resultant HTML should be surrounded
    /// in `[..]`, which is not very easily possible when using `[[bibcite ...]]`.
    BibliographyCite {
        label: Box<Cow<'t, str>>,
        brackets: bool,
        inline: bool,
    },

    /// A bibliography block, containing all the cited items from throughout the page.
    ///
    /// The `index` field is the zero-indexed value of which bibliography block this is.
    BibliographyBlock {
        index: usize,
        title: Option<Box<Cow<'t, str>>>,
        hide: bool,
    },

    #[serde(rename_all = "kebab-case")]
    User {
        name: Box<Cow<'t, str>>,
        show_avatar: bool,
    },

    Date {
        value: Box<DateItem>,
        format: Option<Box<Cow<'t, str>>>,
        hover: bool,
    },

    Color(Box<ColorElement<'t>>),

    Code(Box<CodeBlock<'t>>),

    Math(Box<MathElement<'t>>),

    #[serde(rename_all = "kebab-case")]
    MathInline {
        latex_source: Cow<'t, str>,
    },

    EquationReference(Cow<'t, str>),

    Embed(Box<Embed<'t>>),

    Html {
        contents: Box<Cow<'t, str>>,
        attributes: AttributeMap<'t>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<std::num::NonZeroUsize>,
    },

    Iframe {
        url: Box<Cow<'t, str>>,
        attributes: AttributeMap<'t>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<Box<Cow<'t, str>>>,
    },

    Include(Box<IncludeElement<'t>>),

    Style(Cow<'t, str>),

    LineBreak,

    LineBreaks(NonZeroU32),

    ClearFloat(ClearFloat),

    HorizontalRule,

    /// A partial element.
    ///
    /// This will not appear in final syntax trees, but exists to
    /// facilitate parsing of complicated structures.
    ///
    /// See [`WJ-816`](https://scuttle.atlassian.net/browse/WJ-816).
    Partial(PartialElement<'t>),
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub struct ColorElement<'t> {
    pub color: Cow<'t, str>,
    pub background: bool,
    pub elements: Vec<Element<'t>>,
    #[serde(default)]
    pub attributes: AttributeMap<'t>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub struct AudioElement<'t> {
    pub source: FileSource<'t>,
    pub alignment: Option<FloatAlignment>,
    pub attributes: AttributeMap<'t>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub struct VideoElement<'t> {
    pub source: FileSource<'t>,
    pub alignment: Option<FloatAlignment>,
    pub attributes: AttributeMap<'t>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub struct ImageElement<'t> {
    pub source: ImageSource<'t>,
    pub link: Option<LinkLocation<'t>>,
    pub alignment: Option<FloatAlignment>,
    pub attributes: AttributeMap<'t>,
    pub target: Option<AnchorTarget>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub struct CollapsibleElement<'t> {
    pub elements: Vec<Element<'t>>,
    /// First element rendered outside Wikidot's collapsible content div.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unfolded_tail_start: Option<usize>,
    /// Inline span/size scopes that cross this Wikidot collapsible also
    /// wrap its folded and unfolded handles. These are renderer-owned
    /// compatibility wrappers, not authored collapsible attributes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wikidot_label_spans: Vec<AttributeMap<'t>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wikidot_bottom_label_spans: Option<Vec<AttributeMap<'t>>>,
    /// Inline scopes that were pending when this collapsible opened in
    /// the Wikidot layout materialise as its first children, before the
    /// folded handle.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wikidot_block_open_elements: Vec<Element<'t>>,
    pub attributes: AttributeMap<'t>,
    pub start_open: bool,
    pub show_text: Option<Cow<'t, str>>,
    pub hide_text: Option<Cow<'t, str>>,
    pub show_top: bool,
    pub show_bottom: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub struct WikidotBlockFrameElement<'t> {
    pub attributes: AttributeMap<'t>,
    pub children: Vec<Element<'t>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collapsible_link: Option<WikidotFrameLink<'t>>,
    pub omit_close: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub outer_close_eof: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub struct MathElement<'t> {
    pub name: Option<Cow<'t, str>>,
    pub latex_source: Cow<'t, str>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<Cow<'t, str>>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub wikidot_closer_line_br_prefix: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wikidot_block_open_elements: Vec<Element<'t>>,
    /// Inline span/size scopes that cross this Wikidot math block also
    /// wrap its rendered equation number. These are renderer-owned
    /// compatibility wrappers, not authored math attributes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wikidot_label_spans: Vec<AttributeMap<'t>>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub wikidot_capture_eq: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub struct IncludeElement<'t> {
    pub paragraph_safe: bool,
    pub variables: VariableMap<'t>,
    pub location: PageRef,
    pub elements: Vec<Element<'t>>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub struct WikidotFrameLink<'t> {
    pub text: Option<Cow<'t, str>>,
    pub show: bool,
    pub spans: Vec<AttributeMap<'t>>,
    /// A reopened heading that wraps the link inside the frame.
    pub heading: Option<crate::tree::HeadingReopen<'t>>,
}

impl WikidotFrameLink<'_> {
    pub fn to_owned(&self) -> WikidotFrameLink<'static> {
        WikidotFrameLink {
            text: option_string_to_owned(&self.text),
            show: self.show,
            spans: self.spans.iter().map(AttributeMap::to_owned).collect(),
            heading: self
                .heading
                .as_ref()
                .map(crate::tree::HeadingReopen::to_owned),
        }
    }
}

impl<'t> Element<'t> {
    #[inline]
    pub const fn is_content_separator(&self) -> bool {
        matches!(self, Self::ContentSeparator)
    }

    /// Determines if the element is "unintentional whitespace".
    ///
    /// Specifically, it returns true if the element is:
    /// * `Element::LineBreak`
    /// * `Element::Text` where the contents all have the Unicode property `White_Space`.
    ///
    /// This does not count `Element::LineBreaks` because it is produced intentionally
    /// via `[[lines]]` rather than extra whitespace in between syntactical elements.
    pub fn is_whitespace(&self) -> bool {
        match self {
            Element::LineBreak => true,
            Element::Text(string) if string.chars().all(|c| c.is_whitespace()) => true,
            _ => false,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Element::Container(container) => container.ctype().name(),
            Element::Module(module) => module.name(),
            Element::Text(_) | Element::LiteralText(_) => "Text",
            Element::Raw(_) => "Raw",
            Element::AngleRaw(_) => "AngleRaw",
            Element::Form(_) => "Form",
            Element::Variable(_) => "Variable",
            Element::Email(_) => "Email",
            Element::EmailDescribed { .. } => "EmailDescribed",
            Element::Delayed(_) => "Delayed",
            Element::ContentSeparator => "ContentSeparator",
            Element::Table(_) => "Table",
            Element::TabView(_) => "TabView",
            Element::StandaloneButton(_) => "StandaloneButton",
            Element::SocialButtons(_) => "SocialButtons",
            Element::EmbedVideo(_) => "EmbedVideo",
            Element::Gallery(_) => "Gallery",
            Element::Anchor { .. } => "Anchor",
            Element::AnchorName(_) => "AnchorName",
            Element::Link { .. } => "Link",
            Element::FileLink { .. } => "FileLink",
            Element::Image { .. } => "Image",
            Element::Audio { .. } => "Audio",
            Element::Video { .. } => "Video",
            Element::List { .. } => "List",
            Element::DefinitionList(_) => "DefinitionList",
            Element::RadioButton { .. } => "RadioButton",
            Element::CheckBox { .. } => "CheckBox",
            Element::Collapsible { .. } => "Collapsible",
            Element::WikidotBlockFrame { .. } => "WikidotBlockFrame",
            Element::TableOfContents { .. } => "TableOfContents",
            Element::Footnote(_) => "Footnote",
            Element::FootnoteBlock { .. } => "FootnoteBlock",
            Element::BibliographyCite { .. } => "BibliographyCite",
            Element::BibliographyBlock { .. } => "BibliographyBlock",
            Element::User { .. } => "User",
            Element::Date { .. } => "Date",
            Element::Color { .. } => "Color",
            Element::Code { .. } => "Code",
            Element::Math { .. } => "Math",
            Element::MathInline { .. } => "MathInline",
            Element::EquationReference(_) => "EquationReference",
            Element::Embed(_) => "Embed",
            Element::Html { .. } => "HTML",
            Element::Iframe { .. } => "Iframe",
            Element::Include { .. } => "Include",
            Element::Style(_) => "Style",
            Element::LineBreak => "LineBreak",
            Element::LineBreaks { .. } => "LineBreaks",
            Element::ClearFloat(_) => "ClearFloat",
            Element::HorizontalRule => "HorizontalRule",
            Element::Partial(partial) => partial.name(),
        }
    }

    pub(crate) fn visit_child_slices<'a>(
        &'a self,
        mut visit: impl FnMut(&'a [Element<'t>]),
    ) {
        match self {
            Element::Module(module) => {
                if let Module::HostFragment(fragment) = module.as_ref() {
                    visit(&fragment.children);
                }
            }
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
            Element::Color(color) => visit(&color.elements),
            Element::Collapsible(collapsible) => visit(&collapsible.elements),
            Element::Include(include) => visit(&include.elements),
            Element::WikidotBlockFrame(frame) => visit(&frame.children),
            Element::List { items, .. } => {
                for item in items.iter() {
                    match item {
                        ListItem::Elements { elements, .. } => visit(elements),
                        ListItem::SubList { element } => {
                            visit(std::slice::from_ref(element));
                        }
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
                    visit(elements);
                }
                PartialElement::ListItem(ListItem::SubList { element }) => {
                    visit(std::slice::from_ref(element));
                }
                PartialElement::TableRow(row) => {
                    for cell in &row.cells {
                        visit(&cell.elements);
                    }
                }
                PartialElement::TableCell(cell) => visit(&cell.elements),
                PartialElement::WikidotFoster(elements) => visit(elements),
                PartialElement::WikidotCollapsibleTail(elements) => visit(elements),
                PartialElement::Tab(tab) => visit(&tab.elements),
                PartialElement::RubyText(ruby_text) => visit(&ruby_text.elements),
                PartialElement::WikidotCollapsibleHeadingEnd
                | PartialElement::WikidotEmptyInlineOwner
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

    pub(crate) fn visit_child_slices_mut(
        &mut self,
        mut visit: impl FnMut(&mut [Element<'t>]),
    ) {
        match self {
            Element::Module(module) => {
                if let Module::HostFragment(fragment) = module.as_mut() {
                    visit(&mut fragment.children);
                }
            }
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
            Element::Color(color) => visit(&mut color.elements),
            Element::Collapsible(collapsible) => visit(&mut collapsible.elements),
            Element::Include(include) => visit(&mut include.elements),
            Element::WikidotBlockFrame(frame) => visit(&mut frame.children),
            Element::List { items, .. } => {
                for item in items.iter_mut() {
                    match item {
                        ListItem::Elements { elements, .. } => visit(elements),
                        ListItem::SubList { element } => {
                            visit(std::slice::from_mut(element));
                        }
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
                    visit(elements);
                }
                PartialElement::ListItem(ListItem::SubList { element }) => {
                    visit(std::slice::from_mut(element));
                }
                PartialElement::TableRow(row) => {
                    for cell in &mut row.cells {
                        visit(&mut cell.elements);
                    }
                }
                PartialElement::TableCell(cell) => visit(&mut cell.elements),
                PartialElement::WikidotFoster(elements) => visit(elements),
                PartialElement::WikidotCollapsibleTail(elements) => visit(elements),
                PartialElement::Tab(tab) => visit(&mut tab.elements),
                PartialElement::RubyText(ruby_text) => visit(&mut ruby_text.elements),
                PartialElement::WikidotCollapsibleHeadingEnd
                | PartialElement::WikidotEmptyInlineOwner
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

    pub(crate) fn offset_footnote_indices(&mut self, offset: usize) {
        if offset == 0 {
            return;
        }
        if let Element::Footnote(reference) = self {
            reference.index += offset;
            return;
        }
        self.visit_child_slices_mut(|elements| {
            for element in elements {
                element.offset_footnote_indices(offset);
            }
        });
    }

    /// Determines if this element type is able to be embedded in a paragraph.
    ///
    /// It does *not* look into the interiors of the element, it only does a
    /// surface-level check.
    ///
    /// This is to avoid making the call very expensive, but for a complete
    /// understanding of the paragraph requirements, see the `Elements` return.
    ///
    /// See <https://developer.mozilla.org/en-US/docs/Web/Guide/HTML/Content_categories#phrasing_content>
    pub fn paragraph_safe(&self) -> bool {
        match self {
            Element::Container(container) => container.ctype().paragraph_safe(),
            Element::Module(module) => matches!(
                module.as_ref(),
                Module::HostFragment(fragment)
                    if fragment.placement == HostFragmentPlacement::Inline
            ),
            Element::Text(_)
            | Element::LiteralText(_)
            | Element::Raw(_)
            | Element::AngleRaw(_)
            | Element::Form(_)
            | Element::Variable(_)
            | Element::Email(_)
            | Element::EmailDescribed { .. } => true,
            Element::Delayed(_) => true,
            Element::ContentSeparator => false,
            Element::Table(_) => false,
            Element::TabView(_) => false,
            Element::StandaloneButton(_) => true,
            Element::SocialButtons(_) => true,
            Element::EmbedVideo(_) => false,
            Element::Gallery(_) => false,
            Element::Anchor { .. }
            | Element::AnchorName(_)
            | Element::Link { .. }
            | Element::FileLink { .. } => true,
            Element::Image { .. } => true,
            Element::Audio { .. } => true,
            Element::Video { .. } => true,
            Element::List { .. } => false,
            Element::DefinitionList(_) => false,
            Element::RadioButton { .. } | Element::CheckBox { .. } => true,
            Element::Collapsible { .. } => false,
            Element::WikidotBlockFrame { .. } => false,
            Element::TableOfContents { .. } => false,
            Element::Footnote(_) => true,
            Element::FootnoteBlock { .. } => false,
            Element::BibliographyCite { .. } => true,
            Element::BibliographyBlock { .. } => false,
            Element::User { .. } => true,
            Element::Date { .. } => true,
            Element::Color { .. } => true,
            Element::Code { .. } => false,
            Element::Math { .. } => false,
            Element::MathInline { .. } => true,
            Element::EquationReference(_) => true,
            Element::Embed(_) => false,
            Element::Html { .. } | Element::Iframe { .. } => false,
            Element::Include(include) => include.paragraph_safe,
            Element::Style(_) => false,
            Element::LineBreak | Element::LineBreaks { .. } => true,
            Element::ClearFloat(_) => false,
            Element::HorizontalRule => false,
            Element::Partial(partial) => partial.paragraph_safe(),
        }
    }

    pub(crate) fn is_block_module(&self) -> bool {
        matches!(self, Element::Module(module) if !module.is_inline_host_fragment())
    }

    /// Deep-clones the object, making it an owned version.
    ///
    /// Note that `.to_owned()` on `Cow` just copies the pointer,
    /// it doesn't make an `Cow::Owned(_)` version like its name
    /// suggests.
    pub fn to_owned(&self) -> Element<'static> {
        if on_bounded_tree_stack() {
            return self.to_owned_on_current_stack();
        }
        if element_requires_bounded_tree_stack(self) {
            run_on_bounded_tree_stack("ftml-element-clone", || {
                self.to_owned_on_current_stack()
            })
        } else {
            self.to_owned_on_current_stack()
        }
    }

    pub(crate) fn to_owned_on_current_stack(&self) -> Element<'static> {
        match self {
            Element::Container(container) => {
                Element::Container(Box::new(container.as_ref().to_owned()))
            }
            Element::Module(module) => {
                Element::Module(Box::new(module.as_ref().to_owned()))
            }
            Element::Text(text) => Element::Text(string_to_owned(text)),
            Element::LiteralText(text) => Element::LiteralText(string_to_owned(text)),
            Element::Raw(text) => Element::Raw(string_to_owned(text)),
            Element::AngleRaw(text) => Element::AngleRaw(string_to_owned(text)),
            Element::Form(text) => Element::Form(string_to_owned(text)),
            Element::Variable(name) => Element::Variable(string_to_owned(name)),
            Element::Email(email) => Element::Email(string_to_owned(email)),
            Element::EmailDescribed {
                email,
                label,
                details,
            } => Element::EmailDescribed {
                email: Box::new(string_to_owned(email)),
                label: Box::new(string_to_owned(label)),
                details: details.clone(),
            },
            Element::Delayed(delayed) => Element::Delayed(delayed.to_owned()),
            Element::ContentSeparator => Element::ContentSeparator,
            Element::Table(table) => Element::Table(Box::new(table.as_ref().to_owned())),
            Element::TabView(tabs) => {
                Element::TabView(tabs.iter().map(|item| item.to_owned()).collect())
            }
            Element::StandaloneButton(button) => {
                Element::StandaloneButton(Box::new(button.as_ref().to_owned()))
            }
            Element::SocialButtons(social) => Element::SocialButtons(social.clone()),
            Element::EmbedVideo(embed_video) => {
                Element::EmbedVideo(Box::new(embed_video.as_ref().to_owned()))
            }
            Element::Gallery(gallery) => {
                Element::Gallery(Box::new(gallery.as_ref().to_owned()))
            }
            Element::Anchor {
                target,
                attributes,
                elements,
            } => Element::Anchor {
                target: *target,
                attributes: attributes.to_owned(),
                elements: Box::new(elements_to_owned(elements)),
            },
            Element::AnchorName(name) => Element::AnchorName(string_to_owned(name)),
            Element::Link {
                ltype,
                link,
                label,
                target,
            } => Element::Link {
                ltype: *ltype,
                link: Box::new(link.as_ref().to_owned()),
                label: Box::new(label.as_ref().to_owned()),
                target: *target,
            },
            Element::FileLink { file, label } => Element::FileLink {
                file: Box::new(string_to_owned(file)),
                label: Box::new(string_to_owned(label)),
            },
            Element::List {
                ltype,
                attributes,
                items,
                wikidot_explicit_block,
                wikidot_unclosed,
                wikidot_marker_head_spawn,
            } => Element::List {
                ltype: *ltype,
                attributes: attributes.to_owned(),
                items: Box::new(list_items_to_owned(items)),
                wikidot_explicit_block: *wikidot_explicit_block,
                wikidot_unclosed: *wikidot_unclosed,
                wikidot_marker_head_spawn: *wikidot_marker_head_spawn,
            },
            Element::Image(image) => Element::Image(Box::new(ImageElement {
                source: image.source.to_owned(),
                link: image.link.ref_map(|link| link.to_owned()),
                alignment: image.alignment,
                attributes: image.attributes.to_owned(),
                target: image.target,
            })),
            Element::Audio(audio) => Element::Audio(Box::new(AudioElement {
                source: audio.source.to_owned(),
                alignment: audio.alignment,
                attributes: audio.attributes.to_owned(),
            })),
            Element::Video(video) => Element::Video(Box::new(VideoElement {
                source: video.source.to_owned(),
                alignment: video.alignment,
                attributes: video.attributes.to_owned(),
            })),
            Element::DefinitionList(items) => Element::DefinitionList(
                items.iter().map(|item| item.to_owned()).collect(),
            ),
            Element::RadioButton {
                name,
                checked,
                attributes,
            } => Element::RadioButton {
                name: Box::new(string_to_owned(name)),
                checked: *checked,
                attributes: attributes.to_owned(),
            },
            Element::CheckBox {
                checked,
                attributes,
            } => Element::CheckBox {
                checked: *checked,
                attributes: attributes.to_owned(),
            },
            Element::Collapsible(collapsible) => {
                Element::Collapsible(Box::new(CollapsibleElement {
                    elements: elements_to_owned(&collapsible.elements),
                    unfolded_tail_start: collapsible.unfolded_tail_start,
                    wikidot_label_spans: collapsible
                        .wikidot_label_spans
                        .iter()
                        .map(AttributeMap::to_owned)
                        .collect(),
                    wikidot_bottom_label_spans: collapsible
                        .wikidot_bottom_label_spans
                        .as_ref()
                        .map(|spans| spans.iter().map(AttributeMap::to_owned).collect()),
                    wikidot_block_open_elements: elements_to_owned(
                        &collapsible.wikidot_block_open_elements,
                    ),
                    attributes: collapsible.attributes.to_owned(),
                    start_open: collapsible.start_open,
                    show_text: option_string_to_owned(&collapsible.show_text),
                    hide_text: option_string_to_owned(&collapsible.hide_text),
                    show_top: collapsible.show_top,
                    show_bottom: collapsible.show_bottom,
                }))
            }
            Element::WikidotBlockFrame(frame) => {
                Element::WikidotBlockFrame(Box::new(WikidotBlockFrameElement {
                    attributes: frame.attributes.to_owned(),
                    children: elements_to_owned(&frame.children),
                    collapsible_link: frame
                        .collapsible_link
                        .as_ref()
                        .map(WikidotFrameLink::to_owned),
                    omit_close: frame.omit_close,
                    outer_close_eof: frame.outer_close_eof,
                }))
            }
            Element::TableOfContents {
                align,
                attributes,
                wikidot_label_spans,
            } => Element::TableOfContents {
                align: *align,
                attributes: attributes.to_owned(),
                wikidot_label_spans: Box::new(
                    wikidot_label_spans
                        .iter()
                        .map(|spans| spans.to_owned())
                        .collect(),
                ),
            },
            Element::Footnote(reference) => Element::Footnote(*reference),
            Element::FootnoteBlock {
                title,
                hide,
                wikidot_wrappers,
                wikidot_inline_suffix,
                wikidot_inline_prefix,
                wikidot_tail_attached,
                wikidot_head_attached,
            } => Element::FootnoteBlock {
                title: title.as_ref().map(|title| Box::new(string_to_owned(title))),
                hide: *hide,
                wikidot_wrappers: Box::new(
                    wikidot_wrappers
                        .iter()
                        .map(BibliographyScopeWrapper::to_owned)
                        .collect(),
                ),
                wikidot_inline_suffix: *wikidot_inline_suffix,
                wikidot_inline_prefix: *wikidot_inline_prefix,
                wikidot_tail_attached: *wikidot_tail_attached,
                wikidot_head_attached: *wikidot_head_attached,
            },
            Element::BibliographyCite {
                label,
                brackets,
                inline,
            } => Element::BibliographyCite {
                label: Box::new(string_to_owned(label)),
                brackets: *brackets,
                inline: *inline,
            },
            Element::BibliographyBlock { index, title, hide } => {
                Element::BibliographyBlock {
                    index: *index,
                    title: title.as_ref().map(|title| Box::new(string_to_owned(title))),
                    hide: *hide,
                }
            }
            Element::User { name, show_avatar } => Element::User {
                name: Box::new(string_to_owned(name)),
                show_avatar: *show_avatar,
            },
            Element::Date {
                value,
                format,
                hover,
            } => Element::Date {
                value: Box::new(**value),
                format: format
                    .as_ref()
                    .map(|format| Box::new(string_to_owned(format))),
                hover: *hover,
            },
            Element::Color(color) => Element::Color(Box::new(ColorElement {
                color: string_to_owned(&color.color),
                background: color.background,
                elements: elements_to_owned(&color.elements),
                attributes: color.attributes.to_owned(),
            })),
            Element::Code(code_block) => {
                Element::Code(Box::new(CodeBlock::to_owned(code_block)))
            }
            Element::Math(math) => Element::Math(Box::new(MathElement {
                name: option_string_to_owned(&math.name),
                latex_source: string_to_owned(&math.latex_source),
                environment: option_string_to_owned(&math.environment),
                wikidot_closer_line_br_prefix: math.wikidot_closer_line_br_prefix,
                wikidot_block_open_elements: elements_to_owned(
                    &math.wikidot_block_open_elements,
                ),
                wikidot_label_spans: math
                    .wikidot_label_spans
                    .iter()
                    .map(AttributeMap::to_owned)
                    .collect(),
                wikidot_capture_eq: math.wikidot_capture_eq,
            })),
            Element::MathInline { latex_source } => Element::MathInline {
                latex_source: string_to_owned(latex_source),
            },
            Element::EquationReference(name) => {
                Element::EquationReference(string_to_owned(name))
            }
            Element::Embed(embed) => Element::Embed(Box::new(embed.as_ref().to_owned())),
            Element::Html {
                contents,
                attributes,
                index,
            } => Element::Html {
                contents: Box::new(string_to_owned(contents)),
                attributes: attributes.to_owned(),
                index: *index,
            },
            Element::Iframe {
                url,
                attributes,
                source,
            } => Element::Iframe {
                url: Box::new(string_to_owned(url)),
                attributes: attributes.to_owned(),
                source: source
                    .as_ref()
                    .map(|source| Box::new(string_to_owned(source))),
            },
            Element::Include(include) => Element::Include(Box::new(IncludeElement {
                paragraph_safe: include.paragraph_safe,
                variables: string_map_to_owned(&include.variables),
                location: include.location.to_owned(),
                elements: elements_to_owned(&include.elements),
            })),
            Element::Style(css) => Element::Style(string_to_owned(css)),
            Element::LineBreak => Element::LineBreak,
            Element::LineBreaks(amount) => Element::LineBreaks(*amount),
            Element::ClearFloat(clear_float) => Element::ClearFloat(*clear_float),
            Element::HorizontalRule => Element::HorizontalRule,
            Element::Partial(partial) => Element::Partial(partial.to_owned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::size_of;

    #[test]
    fn element_size_within_bound() {
        eprintln!("Element: {}", size_of::<Element<'static>>());
        eprintln!("Container: {}", size_of::<Container<'static>>());
        eprintln!("Module: {}", size_of::<Module<'static>>());
        eprintln!("DelayedElement: {}", size_of::<DelayedElement<'static>>());
        eprintln!("Table: {}", size_of::<Table<'static>>());
        eprintln!(
            "StandaloneButton: {}",
            size_of::<StandaloneButton<'static>>()
        );
        eprintln!("EmbedVideo: {}", size_of::<EmbedVideo<'static>>());
        eprintln!("Gallery: {}", size_of::<Gallery<'static>>());
        eprintln!("CodeBlock: {}", size_of::<CodeBlock<'static>>());
        eprintln!("Embed: {}", size_of::<Embed<'static>>());
        eprintln!("PartialElement: {}", size_of::<PartialElement<'static>>());
        eprintln!("AttributeMap: {}", size_of::<AttributeMap<'static>>());
        eprintln!("ContainerType: {}", size_of::<crate::tree::ContainerType>());
        eprintln!("ListItem: {}", size_of::<ListItem<'static>>());
        eprintln!(
            "WikidotBlockShell: {}",
            size_of::<crate::tree::WikidotBlockShell<'static>>()
        );
        eprintln!(
            "WikidotBlockCloseKind: {}",
            size_of::<crate::tree::WikidotBlockCloseKind<'static>>()
        );
        eprintln!("TableRow: {}", size_of::<crate::tree::TableRow<'static>>());
        eprintln!(
            "TableCell: {}",
            size_of::<crate::tree::TableCell<'static>>()
        );
        eprintln!("Tab: {}", size_of::<crate::tree::Tab<'static>>());
        eprintln!("RubyText: {}", size_of::<crate::tree::RubyText<'static>>());
        eprintln!("Cow<str>: {}", size_of::<Cow<'static, str>>());
        assert!(size_of::<Element<'static>>() <= 32);
        assert!(size_of::<PartialElement<'static>>() <= 24);
        assert!(size_of::<AttributeMap<'static>>() <= 8);
        assert!(size_of::<DelayedElement<'static>>() <= 24);
        assert_eq!(size_of::<crate::parsing::ExtractedToken>(), 9);
    }

    #[test]
    fn visit_child_slices_mut_descends_into_color_children() {
        let mut colored = Element::Color(Box::new(ColorElement {
            color: Cow::Borrowed("red"),
            background: false,
            elements: vec![Element::Text(Cow::Borrowed("x"))],
            attributes: AttributeMap::new(),
        }));
        let mut visited = 0;
        colored.visit_child_slices_mut(|children| {
            visited += children.len();
            children[0] = Element::LineBreak;
        });
        assert_eq!(visited, 1);
        assert_eq!(
            colored,
            Element::Color(Box::new(ColorElement {
                color: Cow::Borrowed("red"),
                background: false,
                elements: vec![Element::LineBreak],
                attributes: AttributeMap::new(),
            }))
        );
    }

    #[test]
    fn newly_boxed_elements_preserve_serde_shape() {
        let email_empty = Element::EmailDescribed {
            email: Box::new(cow!("a@example.com")),
            label: Box::new(cow!("mail")),
            details: EmailDescriptionDetails::empty(),
        };
        let email_empty_val = serde_json::to_value(&email_empty).unwrap();
        assert_eq!(
            email_empty_val,
            serde_json::json!({
                "element": "email-described",
                "data": {"email": "a@example.com", "label": "mail"}
            })
        );
        assert_eq!(
            serde_json::from_value::<Element<'static>>(email_empty_val).unwrap(),
            email_empty
        );

        let email_full = Element::EmailDescribed {
            email: Box::new(cow!("a@example.com")),
            label: Box::new(cow!("mail")),
            details: EmailDescriptionDetails::new(Some(2), vec![4, 8]),
        };
        let email_full_val = serde_json::to_value(&email_full).unwrap();
        assert_eq!(
            email_full_val,
            serde_json::json!({
                "element": "email-described",
                "data": {
                    "email": "a@example.com",
                    "label": "mail",
                    "claimed-placeholder": 2,
                    "newline-placeholders": [4, 8],
                }
            })
        );
        assert_eq!(
            serde_json::from_value::<Element<'static>>(email_full_val).unwrap(),
            email_full
        );

        let toc_empty = Element::TableOfContents {
            attributes: AttributeMap::new(),
            align: None,
            wikidot_label_spans: Box::new(Vec::new()),
        };
        let toc_empty_val = serde_json::to_value(&toc_empty).unwrap();
        assert_eq!(
            toc_empty_val,
            serde_json::json!({
                "element": "table-of-contents",
                "data": {"attributes": {}, "align": null}
            })
        );
        assert_eq!(
            serde_json::from_value::<Element<'static>>(toc_empty_val).unwrap(),
            toc_empty
        );

        let mut span_attr = AttributeMap::new();
        span_attr.insert("class", cow!("x"));
        let toc_spans = Element::TableOfContents {
            attributes: AttributeMap::new(),
            align: Some(Alignment::Right),
            wikidot_label_spans: Box::new(vec![span_attr]),
        };
        let toc_spans_val = serde_json::to_value(&toc_spans).unwrap();
        assert_eq!(
            toc_spans_val,
            serde_json::json!({
                "element": "table-of-contents",
                "data": {
                    "attributes": {},
                    "align": "right",
                    "wikidot_label_spans": [{"class": "x"}],
                }
            })
        );
        assert_eq!(
            serde_json::from_value::<Element<'static>>(toc_spans_val).unwrap(),
            toc_spans
        );

        let elements = [
            Element::Container(Box::new(Container::new(
                crate::tree::ContainerType::Paragraph,
                vec![Element::Text(cow!("p"))],
                AttributeMap::new(),
            ))),
            Element::List {
                ltype: ListType::Bullet,
                attributes: AttributeMap::new(),
                items: Box::new(vec![ListItem::Elements {
                    attributes: AttributeMap::new(),
                    elements: Box::new(vec![Element::Text(cow!("li"))]),
                }]),
                wikidot_explicit_block: false,
                wikidot_unclosed: false,
                wikidot_marker_head_spawn: false,
            },
            Element::Link {
                ltype: LinkType::Direct,
                link: Box::new(LinkLocation::Url(cow!("https://example.com"))),
                label: Box::new(LinkLabel::Text(cow!("ex"))),
                target: None,
            },
            Element::FileLink {
                file: Box::new(cow!("f.txt")),
                label: Box::new(cow!("file")),
            },
            Element::Anchor {
                target: None,
                attributes: AttributeMap::new(),
                elements: Box::new(vec![Element::Text(cow!("a"))]),
            },
            Element::FootnoteBlock {
                title: Some(Box::new(cow!("Notes"))),
                hide: false,
                wikidot_wrappers: Box::new(Vec::new()),
                wikidot_inline_suffix: false,
                wikidot_inline_prefix: false,
                wikidot_tail_attached: false,
                wikidot_head_attached: false,
            },
            Element::BibliographyCite {
                label: Box::new(cow!("ref1")),
                brackets: true,
                inline: false,
            },
            Element::BibliographyBlock {
                index: 0,
                title: Some(Box::new(cow!("Bib"))),
                hide: false,
            },
            Element::User {
                name: Box::new(cow!("alice")),
                show_avatar: true,
            },
            Element::Date {
                value: Box::new(DateItem::Timestamp(1_700_000_000)),
                format: Some(Box::new(cow!("%Y"))),
                hover: false,
            },
            Element::Html {
                contents: Box::new(cow!("<b>hi</b>")),
                index: None,
                attributes: AttributeMap::new(),
            },
            Element::Iframe {
                url: Box::new(cow!("https://example.com")),
                source: None,
                attributes: AttributeMap::new(),
            },
            Element::RadioButton {
                name: Box::new(cow!("opt")),
                checked: true,
                attributes: AttributeMap::new(),
            },
        ];
        for element in elements {
            let value = serde_json::to_value(&element).unwrap();
            let back: Element<'static> = serde_json::from_value(value).unwrap();
            assert_eq!(back, element);
        }
    }

    #[test]
    fn boxed_payload_serde_shape_is_unchanged() {
        // The boxed payload structs for Color, Audio, and Video must keep
        // the exact JSON shape the struct variants produced before boxing.
        // The expected strings below were captured from the pre-boxing
        // struct-variant serialization.
        fn attrs_with_class() -> AttributeMap<'static> {
            let mut map = AttributeMap::new();
            map.insert("class", Cow::Borrowed("player"));
            map
        }
        let color_empty = Element::Color(Box::new(ColorElement {
            color: Cow::Borrowed("red"),
            background: false,
            elements: vec![Element::Text(Cow::Borrowed("a"))],
            attributes: AttributeMap::new(),
        }));
        let color_attrs = Element::Color(Box::new(ColorElement {
            color: Cow::Borrowed("blue"),
            background: true,
            elements: vec![],
            attributes: attrs_with_class(),
        }));
        let audio = Element::Audio(Box::new(AudioElement {
            source: FileSource::File1 {
                file: Cow::Borrowed("song.mp3"),
            },
            alignment: None,
            attributes: AttributeMap::new(),
        }));
        let video = Element::Video(Box::new(VideoElement {
            source: FileSource::Url(Cow::Borrowed("https://example.com/v.mp4")),
            alignment: None,
            attributes: attrs_with_class(),
        }));
        let cases: [(&str, &Element<'static>, &str); 4] = [
            (
                "color_empty",
                &color_empty,
                r#"{"element":"color","data":{"color":"red","background":false,"elements":[{"element":"text","data":"a"}],"attributes":{}}}"#,
            ),
            (
                "color_attrs",
                &color_attrs,
                r#"{"element":"color","data":{"color":"blue","background":true,"elements":[],"attributes":{"class":"player"}}}"#,
            ),
            (
                "audio",
                &audio,
                r#"{"element":"audio","data":{"source":{"type":"file1","data":{"file":"song.mp3"}},"alignment":null,"attributes":{}}}"#,
            ),
            (
                "video",
                &video,
                r#"{"element":"video","data":{"source":{"type":"url","data":"https://example.com/v.mp4"},"alignment":null,"attributes":{"class":"player"}}}"#,
            ),
        ];
        for (name, element, expected) in cases {
            let json = serde_json::to_string(element).expect("serialize");
            assert_eq!(json, expected, "serialized shape changed for {name}");
            let back: Element<'static> =
                serde_json::from_str(expected).expect("deserialize");
            assert_eq!(&back, element, "round trip mismatch for {name}");
        }
    }
}

#[cfg(test)]
mod targeted_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{HostFragment, RubyText, SourceSha256, Tab};

    fn exercise<'t>(element: &mut Element<'t>) {
        let _name = element.name();
        let _safe = element.paragraph_safe();
        let mut visited = 0usize;
        element.visit_child_slices(|children| visited += children.len());
        element.visit_child_slices_mut(|children| {
            for child in children {
                let _ = child.name();
            }
        });
        let _ = element.to_owned();
        let _ = visited;
    }

    #[test]
    fn host_fragments_and_modules_cover_element_helpers() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[module Rate]]\n@<angle>@\n[[email test@example.com]]x[[/email]]\n\
[[social reddit]]\n[[embedvideo]]payload[[/embedvideo]]\n[[gallery]]\n: a.png\n[[/gallery]]\n\
[[div]]\n|| a ||\n[[/div]]\n[[a href=\"#\"]][[span]]x[[/span]][[/a]]\n\
[[collapsible]]body[[/collapsible]]\n[[tabview]][[tab]]t[[/tab]][[/tabview]]\n\
[[ul]][[li]]x[[/li][[/ul]]\n: k : v\n[[html]]x[[/html]]\n";
        let mut pre = source.to_owned();
        crate::preprocess_for_layout(&mut pre, Layout::Wikidot);
        let tokens = crate::tokenize(&pre);
        let (mut tree, _) = crate::parse(&tokens, &page_info, &settings).into();
        let walk = |elements: &mut Vec<Element<'_>>| {
            for element in elements {
                exercise(element);
            }
        };
        tree.footnotes.push(vec![Element::Text(cow!("footnote"))]);
        let mut bibliography = crate::tree::Bibliography::new();
        bibliography.add(cow!("ref"), vec![Element::Text(cow!("entry"))]);
        tree.bibliographies.push(bibliography);
        let mut elements = std::mem::take(&mut tree.elements);
        walk(&mut elements);
        for (_, elements) in tree
            .bibliographies
            .slice_mut()
            .iter_mut()
            .flat_map(|b| b.slice_mut())
        {
            walk(elements);
        }
        for footnote in &mut tree.footnotes {
            walk(footnote);
        }
        let partials = [
            PartialElement::WikidotFoster(Box::new(vec![Element::Text(cow!("foster"))])),
            PartialElement::WikidotCollapsibleTail(Box::new(vec![Element::Text(cow!(
                "tail"
            ))])),
            PartialElement::Tab(Box::new(Tab {
                label: cow!("tab"),
                elements: vec![Element::Text(cow!("content"))],
                wikidot_label_spans: Vec::new(),
                wikidot_row_cut: None,
            })),
            PartialElement::RubyText(Box::new(RubyText {
                attributes: AttributeMap::new(),
                elements: vec![Element::Text(cow!("ruby"))],
            })),
        ];
        for partial in partials {
            let mut element = Element::Partial(partial);
            exercise(&mut element);
        }
        let mut angle = Element::AngleRaw(cow!("angle"));
        exercise(&mut angle);
        let mut described = Element::EmailDescribed {
            email: Box::new(cow!("a@b.example")),
            label: Box::new(cow!("label")),
            details: EmailDescriptionDetails::new(Some(1), Vec::new()),
        };
        exercise(&mut described);
        let mut separated = Element::ContentSeparator;
        exercise(&mut separated);
        let mut social = Element::SocialButtons(SocialButtons::parse("reddit"));
        exercise(&mut social);
        let mut embed = Element::EmbedVideo(
            serde_json::from_value(serde_json::json!({
                "source": "[[embedvideo]]x[[/embedvideo]]",
                "payload": "x",
                "source-sha256": SourceSha256::digest(
                    "[[embedvideo]]x[[/embedvideo]]",
                )
                .to_hex(),
            }))
            .unwrap(),
        );
        exercise(&mut embed);
        let mut gallery = Element::Gallery(
            serde_json::from_value(serde_json::json!({
                "source": "[[gallery]]",
                "arguments": [],
                "selection": {"type": "current-page-files"},
                "source-sha256": SourceSha256::digest("[[gallery]]").to_hex(),
            }))
            .unwrap(),
        );
        exercise(&mut gallery);
        let mut host_fragment = HostFragment::block("figure", "[[figure]]")
            .with_children(vec![Element::Text(cow!("child"))])
            .into_element();
        exercise(&mut host_fragment);
        let mut ordinary_module = Element::Module(Box::new(Module::Runtime {
            name: cow!("ordinary"),
            arguments: Vec::new(),
            body: cow!(""),
        }));
        exercise(&mut ordinary_module);
    }

    #[test]
    fn mutable_child_visits_cover_tables_frames_lists_definition_lists_and_partials() {
        let cell = crate::tree::TableCell {
            header: false,
            column_span: NonZeroU32::new(1).unwrap(),
            align: None,
            attributes: AttributeMap::new(),
            elements: vec![Element::Text(cow!("cell"))],
        };
        let row = crate::tree::TableRow {
            attributes: AttributeMap::new(),
            cells: vec![cell.clone()],
        };
        let table = Element::Table(Box::new(Table {
            table_type: crate::tree::TableType::Simple,
            attributes: AttributeMap::new(),
            rows: vec![row.clone()],
        }));
        let frame = Element::WikidotBlockFrame(Box::new(WikidotBlockFrameElement {
            attributes: AttributeMap::new(),
            children: vec![Element::Text(cow!("frame"))],
            collapsible_link: None,
            omit_close: false,
            outer_close_eof: false,
        }));
        let sublist = Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
            items: Box::new(vec![ListItem::SubList {
                element: Box::new(Element::Text(cow!("sub"))),
            }]),
        };
        let definition_list =
            Element::DefinitionList(vec![crate::tree::DefinitionListItem {
                key_string: cow!("key"),
                key_elements: vec![Element::Text(cow!("k"))],
                value_elements: vec![Element::Text(cow!("v"))],
            }]);
        let partials = vec![
            Element::Partial(PartialElement::ListItem(ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Box::new(vec![Element::Text(cow!("partial"))]),
            })),
            Element::Partial(PartialElement::ListItem(ListItem::SubList {
                element: Box::new(Element::Text(cow!("partial-sub"))),
            })),
            Element::Partial(PartialElement::TableRow(Box::new(row))),
            Element::Partial(PartialElement::TableCell(Box::new(cell))),
        ];
        let mut elements = vec![table, frame, sublist, definition_list];
        elements.extend(partials);
        for element in &mut elements {
            let mut visited = 0usize;
            element.visit_child_slices(|children| visited += children.len());
            element.visit_child_slices_mut(|children| {
                for child in children {
                    assert!(!child.name().is_empty());
                }
            });
            assert!(visited > 0);
        }
        let equation = Element::Partial(PartialElement::WikidotEquationNumber(
            std::num::NonZeroUsize::new(1).unwrap(),
            Box::new(vec![Element::Text(cow!("equation"))]),
        ));
        let mut visited = 0usize;
        let mut equation = equation;
        equation.visit_child_slices(|children| visited += children.len());
        assert_eq!(visited, 0);
        equation.visit_child_slices_mut(|children| visited += children.len());
        assert_eq!(visited, 0);
    }
}
