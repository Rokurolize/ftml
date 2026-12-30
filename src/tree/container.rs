/*
 * tree/container.rs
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

use super::clone::elements_to_owned;
use super::{Alignment, AttributeMap, Element, Heading, HtmlTag};
use crate::layout::Layout;
use crate::next_index::{NextIndex, TableOfContentsIndex};
use strum_macros::IntoStaticStr;

/// Compact bitflags for parser-internal container state that never crosses AST
/// serialization or HTML rendering.
#[derive(Debug, Clone, Copy, Eq, Default)]
pub(crate) struct WikidotInternalFlags(u64);

impl PartialEq for WikidotInternalFlags {
    #[inline]
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

#[allow(dead_code)]
impl WikidotInternalFlags {
    pub(crate) const EMPTY: Self = Self(0);
    pub(crate) const RETAIN_EMPTY_SPAN: Self = Self(1 << 0);
    pub(crate) const CONTROL_ONLY_PARAGRAPH: Self = Self(1 << 1);
    pub(crate) const CONTROL_ONLY_LIST_ITEM: Self = Self(1 << 2);
    pub(crate) const CENTERED_DIV_CLOSE_PARAGRAPH: Self = Self(1 << 3);
    pub(crate) const CENTERED_RUN_PARAGRAPH: Self = Self(1 << 4);
    pub(crate) const CENTER_MONO_LEADING_SPACE: Self = Self(1 << 5);
    pub(crate) const QUOTE_BLANK_ANCHOR: Self = Self(1 << 6);
    pub(crate) const QUOTE_EMPTY_EXPLICIT_LIST: Self = Self(1 << 7);
    pub(crate) const FORMAT_LABEL_INSIDE_LIST: Self = Self(1 << 8);
    pub(crate) const FORMAT_STOPS_AT_LIST: Self = Self(1 << 9);
    pub(crate) const DEFINITION_TERM_NESTED_SPAN: Self = Self(1 << 10);
    pub(crate) const POST_LIST_BLANK_GAP: Self = Self(1 << 11);
    pub(crate) const LIST_POST_BLANK_GAP: Self = Self(1 << 12);
    pub(crate) const LIST_TAIL_LEAD_SPACE: Self = Self(1 << 13);
    pub(crate) const HTML_LINE_BOUNDARY: Self = Self(1 << 15);
    pub(crate) const DIV_CROSSED_NOTE_EMPTY: Self = Self(1 << 16);
    pub(crate) const COLLAPSIBLE_CROSSED_DIV: Self = Self(1 << 17);
    pub(crate) const WS_MONO_VANISH: Self = Self(1 << 18);
    pub(crate) const CELL_EDGE_LEAD: Self = Self(1 << 19);
    pub(crate) const EMPTY_FOOTNOTE_TAIL_BARE: Self = Self(1 << 20);
    pub(crate) const FOOTNOTE_BLANK_SPAN: Self = Self(1 << 21);
    pub(crate) const BLOCK_CHUNK_PREFIX: Self = Self(1 << 22);
    pub(crate) const SPAN_LIST_CLOSE_TAIL_BARE: Self = Self(1 << 23);
    pub(crate) const SPAN_LIST_CLOSE_TAIL_BLANK: Self = Self(1 << 24);
    pub(crate) const SPAN_LIST_CLOSE_TAIL_BREAK: Self = Self(1 << 25);
    pub(crate) const SPAN_LIST_CLOSE_TAIL_FOLD: Self = Self(1 << 26);
    pub(crate) const SPAN_LIST_CLOSE_TAIL_LEAD: Self = Self(1 << 27);
    pub(crate) const UNDERSTRIKE_LIST_CLOSE_TAIL_BARE: Self = Self(1 << 28);
    pub(crate) const UNDERSTRIKE_LIST_CLOSE_TAIL_BLANK: Self = Self(1 << 29);
    pub(crate) const UNDERSTRIKE_LIST_CLOSE_TAIL_BREAK: Self = Self(1 << 30);
    pub(crate) const UNDERSTRIKE_LIST_CLOSE_TAIL_FOLD: Self = Self(1 << 31);
    pub(crate) const UNDERSTRIKE_LIST_CLOSE_TAIL_LEAD: Self = Self(1 << 32);
    pub(crate) const FORMAT_LABEL_LIST_CLOSE_TAIL_BARE: Self = Self(1 << 33);
    pub(crate) const FORMAT_LABEL_LIST_CLOSE_TAIL_BREAK: Self = Self(1 << 34);
    pub(crate) const DEFLIST_TAIL_BLANK_PARAGRAPH: Self = Self(1 << 35);
    pub(crate) const QUOTED_DEFLIST_TAIL_PARAGRAPH: Self = Self(1 << 36);
    pub(crate) const BLOCKQUOTE_BLOCK_NEWLINES: Self = Self(1 << 37);
    pub(crate) const DEFLIST_TAIL_INLINE_PARAGRAPH: Self = Self(1 << 38);

    #[inline]
    pub(crate) const fn is_empty(self) -> bool {
        self.0 == 0
    }

    #[inline]
    pub(crate) const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[inline]
    pub(crate) fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    #[inline]
    pub(crate) fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub struct Container<'t> {
    #[serde(rename = "type")]
    ctype: ContainerType,
    attributes: AttributeMap<'t>,
    elements: Vec<Element<'t>>,
    #[serde(skip)]
    internal_flags: WikidotInternalFlags,
}

impl<'t> Container<'t> {
    #[inline]
    pub fn new(
        ctype: ContainerType,
        elements: Vec<Element<'t>>,
        attributes: AttributeMap<'t>,
    ) -> Self {
        Container {
            ctype,
            attributes,
            elements,
            internal_flags: WikidotInternalFlags::EMPTY,
        }
    }

    #[inline]
    pub fn ctype(&self) -> ContainerType {
        self.ctype
    }

    #[inline]
    pub fn elements(&self) -> &[Element<'t>] {
        &self.elements
    }

    #[inline]
    pub(crate) fn elements_mut(&mut self) -> &mut Vec<Element<'t>> {
        &mut self.elements
    }

    #[inline]
    pub fn attributes(&self) -> &AttributeMap<'t> {
        &self.attributes
    }

    #[inline]
    pub fn attributes_mut(&mut self) -> &mut AttributeMap<'t> {
        &mut self.attributes
    }

    #[inline]
    #[allow(dead_code)]
    pub(crate) fn has_internal_flag(&self, flag: WikidotInternalFlags) -> bool {
        self.internal_flags.contains(flag)
    }

    #[inline]
    #[allow(dead_code)]
    pub(crate) fn set_internal_flag(&mut self, flag: WikidotInternalFlags) {
        self.internal_flags.insert(flag);
    }

    #[inline]
    #[allow(dead_code)]
    pub(crate) fn clear_internal_flag(&mut self, flag: WikidotInternalFlags) {
        self.internal_flags.remove(flag);
    }

    pub fn to_owned(&self) -> Container<'static> {
        Container {
            ctype: self.ctype,
            attributes: self.attributes.to_owned(),
            elements: elements_to_owned(&self.elements),
            internal_flags: self.internal_flags,
        }
    }
}

impl<'t> From<Container<'t>> for Vec<Element<'t>> {
    fn from(container: Container<'t>) -> Vec<Element<'t>> {
        container.elements
    }
}

impl<'t> From<Box<Container<'t>>> for Vec<Element<'t>> {
    fn from(container: Box<Container<'t>>) -> Vec<Element<'t>> {
        container.elements
    }
}

#[derive(
    Serialize, Deserialize, IntoStaticStr, Debug, Copy, Clone, Hash, PartialEq, Eq,
)]
#[serde(rename_all = "kebab-case")]
pub enum ContainerType {
    Bold,
    Italics,
    Underline,
    Superscript,
    Subscript,
    Strikethrough,
    Monospace,
    Span,
    HeadingLabel,
    Div,
    Mark,
    Blockquote,
    Note,
    Insertion,
    Deletion,
    Hidden,
    Invisible,
    Size,
    Ruby,
    RubyText,
    Paragraph,
    Align(Alignment),
    Header(Heading),
}

impl ContainerType {
    #[inline]
    pub fn name(self) -> &'static str {
        self.into()
    }

    #[inline]
    pub fn html_tag(
        self,
        layout: Layout,
        indexer: &mut dyn NextIndex<TableOfContentsIndex>,
    ) -> HtmlTag {
        match self {
            ContainerType::Bold => HtmlTag::new("strong"),
            ContainerType::Italics => HtmlTag::new("em"),
            ContainerType::Underline => match layout {
                Layout::Wikidot => {
                    HtmlTag::with_style("span", "text-decoration: underline;")
                }
                Layout::Wikijump => HtmlTag::new("u"),
            },
            ContainerType::Superscript => HtmlTag::new("sup"),
            ContainerType::Subscript => HtmlTag::new("sub"),
            ContainerType::Strikethrough => match layout {
                Layout::Wikidot => {
                    HtmlTag::with_style("span", "text-decoration: line-through;")
                }
                Layout::Wikijump => HtmlTag::new("s"),
            },
            ContainerType::Monospace => match layout {
                Layout::Wikidot => HtmlTag::new("tt"),
                Layout::Wikijump => HtmlTag::with_class("code", "wj-monospace"),
            },
            ContainerType::Span => HtmlTag::new("span"),
            ContainerType::HeadingLabel => HtmlTag::new("span"),
            ContainerType::Div => HtmlTag::new("div"),
            ContainerType::Mark => HtmlTag::new("mark"),
            ContainerType::Blockquote => HtmlTag::new("blockquote"),
            ContainerType::Note => match layout {
                Layout::Wikidot => HtmlTag::with_class("div", "wiki-note"),
                Layout::Wikijump => HtmlTag::with_class("div", "wj-note"),
            },
            ContainerType::Insertion => HtmlTag::new("ins"),
            ContainerType::Deletion => HtmlTag::new("del"),
            ContainerType::Hidden => HtmlTag::with_class("span", "wj-hidden"),
            ContainerType::Invisible => HtmlTag::with_class("span", "wj-invisible"),
            ContainerType::Size => HtmlTag::new("span"),
            ContainerType::Ruby => HtmlTag::new("ruby"),
            ContainerType::RubyText => HtmlTag::new("rt"),
            ContainerType::Paragraph => HtmlTag::new("p"),
            ContainerType::Align(alignment) => match layout {
                Layout::Wikidot => HtmlTag::with_style("div", alignment.wd_html_style()),
                Layout::Wikijump => HtmlTag::with_class("div", alignment.wj_html_class()),
            },
            ContainerType::Header(heading) => heading.html_tag(indexer),
        }
    }

    #[inline]
    pub fn paragraph_safe(self) -> bool {
        match self {
            ContainerType::Bold => true,
            ContainerType::Italics => true,
            ContainerType::Underline => true,
            ContainerType::Superscript => true,
            ContainerType::Subscript => true,
            ContainerType::Strikethrough => true,
            ContainerType::Monospace => true,
            ContainerType::Span => true,
            ContainerType::HeadingLabel => true,
            ContainerType::Div => false,
            ContainerType::Mark => true,
            ContainerType::Blockquote => false,
            ContainerType::Note => false,
            ContainerType::Insertion => true,
            ContainerType::Deletion => true,
            ContainerType::Hidden => true,
            ContainerType::Invisible => true,
            ContainerType::Size => true,
            ContainerType::Ruby => true,
            ContainerType::RubyText => true,
            ContainerType::Paragraph => false,
            ContainerType::Align(_) => false,
            ContainerType::Header(_) => false,
        }
    }
}

#[test]
fn container_helpers_preserve_attributes_and_elements() {
    let mut attributes = AttributeMap::new();
    assert!(attributes.insert("class", cow!("marker")));

    let element = Element::Text(cow!("contents"));
    let mut container =
        Container::new(ContainerType::Span, vec![element.clone()], attributes);

    assert_eq!(container.ctype(), ContainerType::Span);
    assert_eq!(container.elements(), std::slice::from_ref(&element));
    assert!(container.attributes().get().contains_key("class"));
    assert!(container.attributes_mut().insert("id", cow!("sample")));

    let owned = container.to_owned();
    assert_eq!(owned.ctype(), ContainerType::Span);
    assert_eq!(owned.elements(), std::slice::from_ref(&element));
    assert!(owned.attributes().get().contains_key("id"));

    let elements: Vec<Element<'_>> = container.into();
    assert_eq!(elements, vec![element]);
}

#[test]
fn container_type_html_tags_and_paragraph_safety() {
    use crate::layout::Layout;
    use crate::next_index::Incrementer;

    let cases = [
        (ContainerType::Bold, "strong", true),
        (ContainerType::Italics, "em", true),
        (ContainerType::Underline, "u", true),
        (ContainerType::Superscript, "sup", true),
        (ContainerType::Subscript, "sub", true),
        (ContainerType::Strikethrough, "s", true),
        (ContainerType::Monospace, "code", true),
        (ContainerType::Span, "span", true),
        (ContainerType::HeadingLabel, "span", true),
        (ContainerType::Div, "div", false),
        (ContainerType::Mark, "mark", true),
        (ContainerType::Blockquote, "blockquote", false),
        (ContainerType::Insertion, "ins", true),
        (ContainerType::Deletion, "del", true),
        (ContainerType::Hidden, "span", true),
        (ContainerType::Invisible, "span", true),
        (ContainerType::Size, "span", true),
        (ContainerType::Ruby, "ruby", true),
        (ContainerType::RubyText, "rt", true),
        (ContainerType::Paragraph, "p", false),
        (ContainerType::Align(Alignment::Left), "div", false),
        (
            ContainerType::Header(Heading {
                level: crate::tree::HeadingLevel::Two,
                has_toc: false,
            }),
            "h2",
            false,
        ),
    ];

    for (ctype, expected_tag, expected_paragraph_safe) in cases {
        let mut indexer = Incrementer::disabled();
        assert_eq!(
            ctype.html_tag(Layout::Wikijump, &mut indexer).tag(),
            expected_tag
        );
        assert_eq!(ctype.paragraph_safe(), expected_paragraph_safe);
    }

    let mut indexer = Incrementer::default();
    assert_eq!(
        ContainerType::Align(Alignment::Right).html_tag(Layout::Wikidot, &mut indexer),
        HtmlTag::with_style("div", "text-align: right;"),
    );

    let mut indexer = Incrementer::default();
    assert_eq!(
        ContainerType::Monospace.html_tag(Layout::Wikidot, &mut indexer),
        HtmlTag::new("tt"),
    );

    let mut indexer = Incrementer::default();
    assert_eq!(
        ContainerType::Strikethrough.html_tag(Layout::Wikidot, &mut indexer),
        HtmlTag::with_style("span", "text-decoration: line-through;"),
    );

    let mut indexer = Incrementer::default();
    assert_eq!(
        ContainerType::Align(Alignment::Right).html_tag(Layout::Wikijump, &mut indexer),
        HtmlTag::with_class("div", "wj-align-right"),
    );
}

#[test]
fn internal_flags_empty_state_tracks_insert_and_remove() {
    let mut flags = WikidotInternalFlags::EMPTY;
    assert!(flags.is_empty());
    flags.insert(WikidotInternalFlags::RETAIN_EMPTY_SPAN);
    assert!(!flags.is_empty());
    assert!(flags.contains(WikidotInternalFlags::RETAIN_EMPTY_SPAN));
    flags.remove(WikidotInternalFlags::RETAIN_EMPTY_SPAN);
    assert!(flags.is_empty());
}
