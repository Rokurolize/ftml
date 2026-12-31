/*
 * tree/partial.rs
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
use super::{
    Alignment, AnchorTarget, AttributeMap, ContainerType, Element, HeadingLevel,
    ListItem, RubyText, Tab, TableCell, TableRow,
};
use crate::parsing::ParseErrorKind;
use std::borrow::Cow;
use std::num::NonZeroUsize;

pub(crate) fn byte_index_u32(byte: usize) -> u32 {
    u32::try_from(byte).unwrap_or(u32::MAX)
}

pub type InlineSizeOpenData<'t> = (Box<Cow<'t, str>>, Box<Cow<'t, str>>, Option<u32>);

#[derive(Serialize, Deserialize, Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum InlineFormatKind {
    Bold,
    Italics,
    Underline,
    Superscript,
    Subscript,
    Strikethrough,
    Monospace,
}

impl InlineFormatKind {
    #[inline]
    pub fn container_type(self) -> ContainerType {
        match self {
            InlineFormatKind::Bold => ContainerType::Bold,
            InlineFormatKind::Italics => ContainerType::Italics,
            InlineFormatKind::Underline => ContainerType::Underline,
            InlineFormatKind::Superscript => ContainerType::Superscript,
            InlineFormatKind::Subscript => ContainerType::Subscript,
            InlineFormatKind::Strikethrough => ContainerType::Strikethrough,
            InlineFormatKind::Monospace => ContainerType::Monospace,
        }
    }

    #[inline]
    pub fn open_marker(self) -> &'static str {
        match self {
            InlineFormatKind::Bold => "**",
            InlineFormatKind::Italics => "//",
            InlineFormatKind::Underline => "__",
            InlineFormatKind::Superscript => "^^",
            InlineFormatKind::Subscript => ",,",
            InlineFormatKind::Strikethrough => "--",
            InlineFormatKind::Monospace => "{{",
        }
    }

    #[inline]
    pub fn close_marker(self) -> &'static str {
        match self {
            InlineFormatKind::Monospace => "}}",
            kind => kind.open_marker(),
        }
    }
}

/// A Wikidot heading that a collapsible head on its line reopens inside the
/// collapsible shell frames.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct HeadingReopen<'t> {
    pub level: HeadingLevel,
    pub id: Option<Cow<'t, str>>,
    pub label_empty: bool,
    pub label_had_trailing_space: bool,
}

impl<'t> HeadingReopen<'t> {
    pub fn to_owned(&self) -> HeadingReopen<'static> {
        HeadingReopen {
            level: self.level,
            id: self.id.as_ref().map(|id| Cow::Owned(id.to_string())),
            label_empty: self.label_empty,
            label_had_trailing_space: self.label_had_trailing_space,
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct WikidotCollapsibleShellData<'t> {
    pub start_open: bool,
    pub show_text: Option<Cow<'t, str>>,
    pub hide_text: Option<Cow<'t, str>>,
    pub show_top: bool,
    pub show_bottom: bool,
    pub reopen_heading: Option<HeadingReopen<'t>>,
}

impl<'t> WikidotCollapsibleShellData<'t> {
    pub fn to_owned(&self) -> WikidotCollapsibleShellData<'static> {
        WikidotCollapsibleShellData {
            start_open: self.start_open,
            show_text: self
                .show_text
                .as_ref()
                .map(|text| Cow::Owned(text.to_string())),
            hide_text: self
                .hide_text
                .as_ref()
                .map(|text| Cow::Owned(text.to_string())),
            show_top: self.show_top,
            show_bottom: self.show_bottom,
            reopen_heading: self.reopen_heading.as_ref().map(HeadingReopen::to_owned),
        }
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum WikidotBlockShell<'t> {
    Div {
        head: u32,
        attributes: AttributeMap<'t>,
        scored: bool,
        /// The flat pair's scan closer sits on a heading line, where the
        /// heading barrier consumes it before any block close can be
        /// emitted: the frame will never close mid-parse, so the root
        /// frame assembly must close it instead of flushing it unclosed.
        outer_close_eof: bool,
    },
    Collapsible {
        head: u32,
        #[serde(flatten)]
        data: Box<WikidotCollapsibleShellData<'t>>,
        /// See `Div::outer_close_eof`.
        outer_close_eof: bool,
    },
    Note {
        head: u32,
        /// See `Div::outer_close_eof`.
        outer_close_eof: bool,
    },
    Align {
        head: u32,
        alignment: Alignment,
        /// See `Div::outer_close_eof`.
        outer_close_eof: bool,
    },
}

impl<'t> WikidotBlockShell<'t> {
    pub(crate) fn head_index(&self) -> u32 {
        match self {
            WikidotBlockShell::Div { head, .. }
            | WikidotBlockShell::Collapsible { head, .. }
            | WikidotBlockShell::Note { head, .. }
            | WikidotBlockShell::Align { head, .. } => *head,
        }
    }

    pub fn head_byte(&self) -> usize {
        match self {
            WikidotBlockShell::Div { head, .. }
            | WikidotBlockShell::Collapsible { head, .. }
            | WikidotBlockShell::Note { head, .. }
            | WikidotBlockShell::Align { head, .. } => {
                usize::try_from(*head).unwrap_or(usize::MAX)
            }
        }
    }

    pub fn to_owned(&self) -> WikidotBlockShell<'static> {
        match self {
            WikidotBlockShell::Div {
                head,
                attributes,
                scored,
                outer_close_eof,
            } => WikidotBlockShell::Div {
                head: *head,
                attributes: attributes.to_owned(),
                scored: *scored,
                outer_close_eof: *outer_close_eof,
            },
            WikidotBlockShell::Collapsible {
                head,
                data,
                outer_close_eof,
            } => WikidotBlockShell::Collapsible {
                head: *head,
                data: Box::new(data.as_ref().to_owned()),
                outer_close_eof: *outer_close_eof,
            },
            WikidotBlockShell::Note {
                head,
                outer_close_eof,
            } => WikidotBlockShell::Note {
                head: *head,
                outer_close_eof: *outer_close_eof,
            },
            WikidotBlockShell::Align {
                head,
                alignment,
                outer_close_eof,
            } => WikidotBlockShell::Align {
                head: *head,
                alignment: *alignment,
                outer_close_eof: *outer_close_eof,
            },
        }
    }
}

/// How the source lines directly above a div closer form the body's
/// trailing lone-break paragraph, classified at close formation
/// (PARA-RAW-PROBE, live probes muse-probe-para-raw-*).
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WikidotTrailingRawShape {
    /// Two raw lines (`@@@@` over `@@@@`): the paragraph's sole break is
    /// the join between them, which live renders as content.
    Pair,
    /// One raw line: the paragraph's sole break is the join to the
    /// closer line, a closer artifact live drops.
    Single,
    /// Anything else (quoted raw lines, other empty constructs): the
    /// classification does not apply.
    Other,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Hash)]
pub enum WikidotBlockCloseKind<'t> {
    Div {
        head: u32,
        scored: bool,
        /// g10res: a crossed list tail ending at this closer keeps its
        /// final break (u-second-frame probe); set at emission when the
        /// closer is the recorded tail terminator.
        keep_trailing_break: bool,
        /// PARA-RAW-PROBE: classification of the body's trailing
        /// raw-line lone-break paragraph, from the source lines above
        /// this closer.
        trailing_raw: WikidotTrailingRawShape,
        pipe_suffix_spaced: bool,
        joins_line_rule: bool,
    },
    Collapsible {
        head: u32,
    },
    CollapsibleCrossedBottom {
        head: u32,
        hide_text: Option<Box<Cow<'t, str>>>,
    },
    Note {
        head: u32,
    },
    Align {
        head: u32,
        crossed_blockquote: bool,
        crossed_li_tail: bool,
    },
    BibliographyCrossed {
        head: u32,
        frames: u32,
    },
}

impl WikidotBlockCloseKind<'_> {
    pub(crate) fn head_index(&self) -> u32 {
        match self {
            WikidotBlockCloseKind::Div { head, .. }
            | WikidotBlockCloseKind::Collapsible { head }
            | WikidotBlockCloseKind::CollapsibleCrossedBottom { head, .. }
            | WikidotBlockCloseKind::Note { head }
            | WikidotBlockCloseKind::Align { head, .. }
            | WikidotBlockCloseKind::BibliographyCrossed { head, .. } => *head,
        }
    }

    pub fn head(&self) -> usize {
        match self {
            WikidotBlockCloseKind::Div { head, .. }
            | WikidotBlockCloseKind::Collapsible { head }
            | WikidotBlockCloseKind::CollapsibleCrossedBottom { head, .. }
            | WikidotBlockCloseKind::Note { head }
            | WikidotBlockCloseKind::Align { head, .. }
            | WikidotBlockCloseKind::BibliographyCrossed { head, .. } => {
                usize::try_from(*head).unwrap_or(usize::MAX)
            }
        }
    }

    pub fn rendered_frames(&self) -> usize {
        match self {
            WikidotBlockCloseKind::Collapsible { .. } => 3,
            WikidotBlockCloseKind::CollapsibleCrossedBottom { .. } => 3,
            WikidotBlockCloseKind::BibliographyCrossed { .. } => 0,
            _ => 1,
        }
    }

    pub fn to_owned(&self) -> WikidotBlockCloseKind<'static> {
        match self {
            WikidotBlockCloseKind::Div {
                head,
                scored,
                keep_trailing_break,
                trailing_raw,
                pipe_suffix_spaced,
                joins_line_rule,
            } => WikidotBlockCloseKind::Div {
                head: *head,
                scored: *scored,
                keep_trailing_break: *keep_trailing_break,
                trailing_raw: *trailing_raw,
                pipe_suffix_spaced: *pipe_suffix_spaced,
                joins_line_rule: *joins_line_rule,
            },
            WikidotBlockCloseKind::Collapsible { head } => {
                WikidotBlockCloseKind::Collapsible { head: *head }
            }
            WikidotBlockCloseKind::CollapsibleCrossedBottom { head, hide_text } => {
                WikidotBlockCloseKind::CollapsibleCrossedBottom {
                    head: *head,
                    hide_text: hide_text
                        .as_ref()
                        .map(|text| Box::new(Cow::Owned(text.to_string()))),
                }
            }
            WikidotBlockCloseKind::Note { head } => {
                WikidotBlockCloseKind::Note { head: *head }
            }
            WikidotBlockCloseKind::Align {
                head,
                crossed_blockquote,
                crossed_li_tail,
            } => WikidotBlockCloseKind::Align {
                head: *head,
                crossed_blockquote: *crossed_blockquote,
                crossed_li_tail: *crossed_li_tail,
            },
            WikidotBlockCloseKind::BibliographyCrossed { head, frames } => {
                WikidotBlockCloseKind::BibliographyCrossed {
                    head: *head,
                    frames: *frames,
                }
            }
        }
    }

    pub fn head_byte(&self) -> usize {
        self.head()
    }
}

/// Part of an element, as returned by a rule.
///
/// These are used by specific rules attempting to
/// build complex or nested structures. From any other
/// context, they are errors are parsing will fail.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[allow(clippy::box_collection)]
pub enum PartialElement<'t> {
    WikidotEmptyInlineOwner,

    WikidotBlockOpen(WikidotBlockShell<'t>),

    WikidotBlockClose(WikidotBlockCloseKind<'t>),

    WikidotFoster(Box<Vec<Element<'t>>>),

    /// The rest of a heading line after a collapsible head, placed inside the
    /// reopened heading frame.
    WikidotCollapsibleTail(Box<Vec<Element<'t>>>),

    /// Ends the reopened heading and closes the collapsible shell frames that
    /// the heading line opened.
    WikidotCollapsibleHeadingEnd,

    InlineSizeOpen(Box<InlineSizeOpenData<'t>>),

    InlineSizeClose(Box<Cow<'t, str>>),

    InlineSpanOpen(AttributeMap<'t>, Box<Cow<'t, str>>, bool),

    InlineSpanClose(Box<Cow<'t, str>>),

    InlineFormatOpen(InlineFormatKind),

    InlineFormatClose(InlineFormatKind),

    InlineColorOpen(Box<Cow<'t, str>>, bool),

    InlineColorClose,

    InlineAnchorOpen(AttributeMap<'t>, Option<AnchorTarget>),

    InlineAnchorClose(Box<Cow<'t, str>>),

    ListItem(ListItem<'t>),

    TableRow(Box<TableRow<'t>>),

    TableCell(Box<TableCell<'t>>),

    Tab(Box<Tab<'t>>),

    RubyText(Box<RubyText<'t>>),

    /// Never produced by the parser; render-time only.
    WikidotEquationNumber(NonZeroUsize, Box<Vec<Element<'t>>>),
}

impl PartialElement<'_> {
    pub fn name(&self) -> &'static str {
        match self {
            PartialElement::WikidotEmptyInlineOwner => "WikidotEmptyInlineOwner",
            PartialElement::WikidotBlockOpen(_) => "WikidotBlockOpen",
            PartialElement::WikidotBlockClose(_) => "WikidotBlockClose",
            PartialElement::WikidotFoster(_) => "WikidotFoster",
            PartialElement::WikidotCollapsibleTail(_) => "WikidotCollapsibleTail",
            PartialElement::WikidotCollapsibleHeadingEnd => {
                "WikidotCollapsibleHeadingEnd"
            }
            PartialElement::InlineSizeOpen(..) => "InlineSizeOpen",
            PartialElement::InlineSizeClose(_) => "InlineSizeClose",
            PartialElement::InlineSpanOpen(..) => "InlineSpanOpen",
            PartialElement::InlineSpanClose(_) => "InlineSpanClose",
            PartialElement::InlineFormatOpen(_) => "InlineFormatOpen",
            PartialElement::InlineFormatClose(_) => "InlineFormatClose",
            PartialElement::InlineColorOpen(..) => "InlineColorOpen",
            PartialElement::InlineColorClose => "InlineColorClose",
            PartialElement::InlineAnchorOpen(..) => "InlineAnchorOpen",
            PartialElement::InlineAnchorClose(_) => "InlineAnchorClose",
            PartialElement::ListItem(_) => "ListItem",
            PartialElement::TableRow(_) => "TableRow",
            PartialElement::TableCell(_) => "TableCell",
            PartialElement::Tab(_) => "Tab",
            PartialElement::RubyText(_) => "RubyText",
            PartialElement::WikidotEquationNumber(..) => "WikidotEquationNumber",
        }
    }
    #[inline]
    pub fn parse_error_kind(&self) -> ParseErrorKind {
        match self {
            PartialElement::WikidotEmptyInlineOwner
            | PartialElement::WikidotBlockOpen(_)
            | PartialElement::WikidotBlockClose(_)
            | PartialElement::WikidotFoster(_)
            | PartialElement::WikidotCollapsibleTail(_)
            | PartialElement::WikidotCollapsibleHeadingEnd
            | PartialElement::InlineSizeOpen(..)
            | PartialElement::InlineSizeClose(_)
            | PartialElement::InlineSpanOpen(..)
            | PartialElement::InlineSpanClose(_)
            | PartialElement::InlineFormatOpen(_)
            | PartialElement::InlineFormatClose(_)
            | PartialElement::InlineColorOpen(..)
            | PartialElement::InlineColorClose
            | PartialElement::InlineAnchorOpen(..)
            | PartialElement::InlineAnchorClose(_) => ParseErrorKind::NoRulesMatch,
            PartialElement::ListItem(_) => ParseErrorKind::ListItemOutsideList,
            PartialElement::TableRow(_) => ParseErrorKind::TableRowOutsideTable,
            PartialElement::TableCell(_) => ParseErrorKind::TableCellOutsideTable,
            PartialElement::Tab(_) => ParseErrorKind::TabOutsideTabView,
            PartialElement::RubyText(_) => ParseErrorKind::RubyTextOutsideRuby,
            PartialElement::WikidotEquationNumber(..) => ParseErrorKind::NoRulesMatch,
        }
    }

    pub fn to_owned(&self) -> PartialElement<'static> {
        match self {
            PartialElement::WikidotEmptyInlineOwner => {
                PartialElement::WikidotEmptyInlineOwner
            }
            PartialElement::WikidotBlockOpen(shell) => {
                PartialElement::WikidotBlockOpen(shell.to_owned())
            }
            PartialElement::WikidotBlockClose(kind) => {
                PartialElement::WikidotBlockClose(kind.to_owned())
            }
            PartialElement::WikidotFoster(elements) => {
                PartialElement::WikidotFoster(Box::new(elements_to_owned(elements)))
            }
            PartialElement::WikidotCollapsibleTail(elements) => {
                PartialElement::WikidotCollapsibleTail(Box::new(elements_to_owned(
                    elements,
                )))
            }
            PartialElement::WikidotCollapsibleHeadingEnd => {
                PartialElement::WikidotCollapsibleHeadingEnd
            }
            PartialElement::InlineSizeOpen(data) => {
                let (value, head, empty_raw_units) = data.as_ref();
                PartialElement::InlineSizeOpen(Box::new((
                    Box::new(Cow::Owned(value.to_string())),
                    Box::new(Cow::Owned(head.to_string())),
                    *empty_raw_units,
                )))
            }
            PartialElement::InlineSizeClose(source) => {
                PartialElement::InlineSizeClose(Box::new(Cow::Owned(source.to_string())))
            }
            PartialElement::InlineSpanOpen(attributes, head, separator) => {
                PartialElement::InlineSpanOpen(
                    attributes.to_owned(),
                    Box::new(Cow::Owned(head.to_string())),
                    *separator,
                )
            }
            PartialElement::InlineSpanClose(source) => {
                PartialElement::InlineSpanClose(Box::new(Cow::Owned(source.to_string())))
            }
            PartialElement::InlineFormatOpen(kind) => {
                PartialElement::InlineFormatOpen(*kind)
            }
            PartialElement::InlineFormatClose(kind) => {
                PartialElement::InlineFormatClose(*kind)
            }
            PartialElement::InlineColorOpen(color, background) => {
                PartialElement::InlineColorOpen(
                    Box::new(Cow::Owned(color.to_string())),
                    *background,
                )
            }
            PartialElement::InlineColorClose => PartialElement::InlineColorClose,
            PartialElement::InlineAnchorOpen(attributes, target) => {
                PartialElement::InlineAnchorOpen(attributes.to_owned(), *target)
            }
            PartialElement::InlineAnchorClose(source) => {
                PartialElement::InlineAnchorClose(Box::new(Cow::Owned(
                    source.to_string(),
                )))
            }
            PartialElement::ListItem(list_item) => {
                PartialElement::ListItem(list_item.to_owned())
            }
            PartialElement::TableRow(table_row) => {
                PartialElement::TableRow(Box::new(table_row.as_ref().to_owned()))
            }
            PartialElement::TableCell(table_cell) => {
                PartialElement::TableCell(Box::new(table_cell.as_ref().to_owned()))
            }
            PartialElement::Tab(tab) => {
                PartialElement::Tab(Box::new(tab.as_ref().to_owned()))
            }
            PartialElement::RubyText(text) => {
                PartialElement::RubyText(Box::new(text.as_ref().to_owned()))
            }
            PartialElement::WikidotEquationNumber(index, elements) => {
                PartialElement::WikidotEquationNumber(
                    *index,
                    Box::new(elements_to_owned(elements)),
                )
            }
        }
    }

    #[inline]
    pub fn paragraph_safe(&self) -> bool {
        self.is_inline_format_control()
    }

    #[inline]
    pub(crate) fn is_wikidot_block_control(&self) -> bool {
        matches!(
            self,
            PartialElement::WikidotBlockOpen(_) | PartialElement::WikidotBlockClose(_)
        )
    }

    pub(crate) fn is_inline_format_control(&self) -> bool {
        matches!(
            self,
            PartialElement::WikidotEmptyInlineOwner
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
        )
    }
}

#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, Hash)]
pub enum AcceptsPartial {
    #[default]
    None,
    ListItem,
    TableRow,
    TableCell,
    Tab,
    Ruby,
}

impl AcceptsPartial {
    pub fn matches(self, partial: &PartialElement) -> bool {
        matches!(
            (self, partial),
            (AcceptsPartial::ListItem, PartialElement::ListItem(_))
                | (AcceptsPartial::TableRow, PartialElement::TableRow(_))
                | (AcceptsPartial::TableCell, PartialElement::TableCell(_))
                | (AcceptsPartial::Tab, PartialElement::Tab(_))
                | (AcceptsPartial::Ruby, PartialElement::RubyText(_))
                | (AcceptsPartial::TableRow, PartialElement::WikidotFoster(_))
                | (AcceptsPartial::TableCell, PartialElement::WikidotFoster(_))
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{AttributeMap, ListItem, RubyText, Tab, TableCell, TableRow};
    use std::num::NonZeroU32;

    fn partials() -> Vec<(PartialElement<'static>, &'static str, ParseErrorKind)> {
        vec![
            (
                PartialElement::ListItem(ListItem::Elements {
                    attributes: AttributeMap::new(),
                    elements: vec![text!("item")],
                }),
                "ListItem",
                ParseErrorKind::ListItemOutsideList,
            ),
            (
                PartialElement::TableRow(Box::new(TableRow {
                    attributes: AttributeMap::new(),
                    cells: vec![],
                })),
                "TableRow",
                ParseErrorKind::TableRowOutsideTable,
            ),
            (
                PartialElement::TableCell(Box::new(TableCell {
                    header: false,
                    column_span: NonZeroU32::new(1).unwrap(),
                    align: None,
                    attributes: AttributeMap::new(),
                    elements: vec![text!("cell")],
                })),
                "TableCell",
                ParseErrorKind::TableCellOutsideTable,
            ),
            (
                PartialElement::Tab(Box::new(Tab {
                    label: cow!("tab"),
                    elements: vec![text!("contents")],
                    wikidot_label_spans: Vec::new(),
                    wikidot_row_cut: None,
                })),
                "Tab",
                ParseErrorKind::TabOutsideTabView,
            ),
            (
                PartialElement::RubyText(Box::new(RubyText {
                    attributes: AttributeMap::new(),
                    elements: vec![text!("annotation")],
                })),
                "RubyText",
                ParseErrorKind::RubyTextOutsideRuby,
            ),
        ]
    }

    #[test]
    fn partial_element_helpers_cover_all_variants() {
        for (partial, name, parse_error_kind) in partials() {
            assert_eq!(partial.name(), name);
            assert_eq!(partial.parse_error_kind(), parse_error_kind);
            assert_eq!(partial.to_owned(), partial);
        }
        for partial in [
            PartialElement::InlineSizeOpen(Box::new((
                Box::new(cow!("font-size: larger;")),
                Box::new(cow!("")),
                None,
            ))),
            PartialElement::InlineSizeClose(Box::new(cow!("[[/SiZe]]"))),
            PartialElement::InlineSpanOpen(AttributeMap::new(), Box::new(cow!("")), false),
            PartialElement::InlineSpanClose(Box::new(cow!("[[/span]]"))),
            PartialElement::InlineFormatOpen(InlineFormatKind::Bold),
            PartialElement::InlineFormatClose(InlineFormatKind::Monospace),
            PartialElement::InlineColorOpen(Box::new(cow!("red")), false),
            PartialElement::InlineColorClose,
            PartialElement::InlineAnchorOpen(AttributeMap::new(), None),
            PartialElement::InlineAnchorClose(Box::new(cow!("[[/a]]"))),
        ] {
            assert!(partial.is_inline_format_control());
            assert_eq!(partial.to_owned(), partial);
        }
    }

    #[test]
    fn wikidot_block_close_partial_copies_to_owned() {
        let partial = PartialElement::WikidotBlockClose(WikidotBlockCloseKind::Div {
            head: 0,
            scored: true,
            keep_trailing_break: false,
            trailing_raw: WikidotTrailingRawShape::Other,
            pipe_suffix_spaced: true,
            joins_line_rule: false,
        });
        assert_eq!(partial.name(), "WikidotBlockClose");
        assert_eq!(partial.parse_error_kind(), ParseErrorKind::NoRulesMatch);
        assert_eq!(partial.to_owned(), partial);
    }

    #[test]
    fn accepts_partial_matches_only_expected_variants() {
        let partials = partials();
        let acceptances = [
            AcceptsPartial::ListItem,
            AcceptsPartial::TableRow,
            AcceptsPartial::TableCell,
            AcceptsPartial::Tab,
            AcceptsPartial::Ruby,
        ];
        assert_eq!(
            partials.len(),
            acceptances.len(),
            "partials and acceptances arrays must have the same length",
        );

        for (index, (partial, _, _)) in partials.iter().enumerate() {
            assert!(!AcceptsPartial::None.matches(partial));

            for (acceptance_index, acceptance) in acceptances.iter().copied().enumerate()
            {
                assert_eq!(
                    acceptance.matches(partial),
                    acceptance_index == index,
                    "{acceptance:?} matched {} unexpectedly",
                    partial.name(),
                );
            }
        }
    }
}

#[cfg(test)]
mod targeted_tests {
    use super::*;

    #[test]
    fn boxed_partial_variants_preserve_serde_shape() {
        let size = PartialElement::InlineSizeOpen(Box::new((
            Box::new(cow!("font-size: larger;")),
            Box::new(cow!("[[size larger]]")),
            Some(7),
        )));
        let size_val = serde_json::to_value(&size).unwrap();
        assert_eq!(
            size_val,
            serde_json::json!({
                "InlineSizeOpen": ["font-size: larger;", "[[size larger]]", 7],
            })
        );
        assert_eq!(
            serde_json::from_value::<PartialElement<'static>>(size_val).unwrap(),
            size
        );

        let shell = WikidotBlockShell::Collapsible {
            head: 4,
            data: Box::new(WikidotCollapsibleShellData {
                start_open: true,
                show_text: Some(Cow::Borrowed("show")),
                hide_text: Some(Cow::Borrowed("hide")),
                show_top: true,
                show_bottom: false,
                reopen_heading: Some(HeadingReopen {
                    level: HeadingLevel::One,
                    id: Some(Cow::Borrowed("id")),
                    label_empty: false,
                    label_had_trailing_space: true,
                }),
            }),
            outer_close_eof: true,
        };
        let shell_val = serde_json::to_value(&shell).unwrap();
        assert_eq!(
            shell_val,
            serde_json::json!({
                "Collapsible": {
                    "head": 4,
                    "start_open": true,
                    "show_text": "show",
                    "hide_text": "hide",
                    "show_top": true,
                    "show_bottom": false,
                    "reopen_heading": {
                        "level": 1,
                        "id": "id",
                        "label_empty": false,
                        "label_had_trailing_space": true,
                    },
                    "outer_close_eof": true,
                }
            })
        );
        assert_eq!(
            serde_json::from_value::<WikidotBlockShell<'static>>(shell_val).unwrap(),
            shell
        );

        let close = WikidotBlockCloseKind::CollapsibleCrossedBottom {
            head: 3,
            hide_text: Some(Box::new(Cow::Borrowed("hide"))),
        };
        let close_val = serde_json::to_value(&close).unwrap();
        assert_eq!(
            close_val,
            serde_json::json!({
                "CollapsibleCrossedBottom": {
                    "head": 3,
                    "hide_text": "hide",
                }
            })
        );
        assert_eq!(
            serde_json::from_value::<WikidotBlockCloseKind<'static>>(close_val).unwrap(),
            close
        );
        assert_eq!(byte_index_u32(42), 42);
        assert_eq!(byte_index_u32(usize::MAX), u32::MAX);
    }

    #[test]
    fn wikidot_block_shell_and_close_variants_copy_and_count_frames() {
        let attributes = AttributeMap::new();
        let shells = [
            WikidotBlockShell::Div {
                head: 3,
                attributes: attributes.clone(),
                scored: true,
                outer_close_eof: false,
            },
            WikidotBlockShell::Collapsible {
                head: 4,
                data: Box::new(WikidotCollapsibleShellData {
                    start_open: true,
                    show_text: Some(Cow::Borrowed("show")),
                    hide_text: Some(Cow::Borrowed("hide")),
                    show_top: true,
                    show_bottom: false,
                    reopen_heading: Some(HeadingReopen {
                        level: HeadingLevel::One,
                        id: Some(Cow::Borrowed("id")),
                        label_empty: false,
                        label_had_trailing_space: true,
                    }),
                }),
                outer_close_eof: true,
            },
            WikidotBlockShell::Note {
                head: 5,
                outer_close_eof: true,
            },
            WikidotBlockShell::Align {
                head: 6,
                alignment: Alignment::Center,
                outer_close_eof: false,
            },
        ];
        for shell in shells {
            let owned = shell.to_owned();
            assert_eq!(owned, shell);
            assert_eq!(owned.head_byte(), shell.head_byte());
            assert_eq!(owned.head_index(), shell.head_index());
        }
        let closers = [
            (
                WikidotBlockCloseKind::Div {
                    head: 1,
                    scored: false,
                    keep_trailing_break: true,
                    trailing_raw: WikidotTrailingRawShape::Pair,
                    pipe_suffix_spaced: false,
                    joins_line_rule: false,
                },
                1,
            ),
            (WikidotBlockCloseKind::Collapsible { head: 2 }, 3),
            (
                WikidotBlockCloseKind::CollapsibleCrossedBottom {
                    head: 3,
                    hide_text: Some(Box::new(Cow::Borrowed("hide"))),
                },
                3,
            ),
            (WikidotBlockCloseKind::Note { head: 4 }, 1),
            (
                WikidotBlockCloseKind::Align {
                    head: 5,
                    crossed_blockquote: true,
                    crossed_li_tail: false,
                },
                1,
            ),
            (
                WikidotBlockCloseKind::BibliographyCrossed { head: 6, frames: 2 },
                0,
            ),
        ];
        for (closer, frames) in closers {
            assert_eq!(closer.rendered_frames(), frames);
            assert_eq!(closer.to_owned(), closer);
            assert_eq!(closer.head(), closer.head_byte());
            assert_eq!(closer.head_index(), closer.head() as u32);
        }
    }

    #[test]
    fn partial_element_remaining_variants_have_names_and_copy() {
        let size = std::num::NonZeroUsize::new(2).unwrap();
        let partials = [
            PartialElement::WikidotEmptyInlineOwner,
            PartialElement::WikidotBlockOpen(WikidotBlockShell::Note {
                head: 1,
                outer_close_eof: false,
            }),
            PartialElement::WikidotBlockClose(WikidotBlockCloseKind::Note { head: 2 }),
            PartialElement::WikidotFoster(Box::new(vec![text!("foster")])),
            PartialElement::WikidotCollapsibleTail(Box::new(vec![text!("tail")])),
            PartialElement::WikidotCollapsibleHeadingEnd,
            PartialElement::WikidotEquationNumber(
                size,
                Box::new(vec![text!("equation")]),
            ),
        ];
        let names = [
            "WikidotEmptyInlineOwner",
            "WikidotBlockOpen",
            "WikidotBlockClose",
            "WikidotFoster",
            "WikidotCollapsibleTail",
            "WikidotCollapsibleHeadingEnd",
            "WikidotEquationNumber",
        ];
        for (partial, name) in partials.into_iter().zip(names) {
            assert_eq!(partial.name(), name);
            assert_eq!(partial.parse_error_kind(), ParseErrorKind::NoRulesMatch);
            assert_eq!(partial.to_owned(), partial);
            assert_eq!(partial.paragraph_safe(), partial.is_inline_format_control());
        }
    }

    #[test]
    fn inline_format_and_color_partials_have_names_and_error_kinds() {
        let partials = [
            (
                PartialElement::InlineFormatOpen(InlineFormatKind::Bold),
                "InlineFormatOpen",
            ),
            (
                PartialElement::InlineFormatClose(InlineFormatKind::Monospace),
                "InlineFormatClose",
            ),
            (
                PartialElement::InlineColorOpen(Box::new(cow!("red")), true),
                "InlineColorOpen",
            ),
            (PartialElement::InlineColorClose, "InlineColorClose"),
        ];
        for (partial, name) in partials {
            assert_eq!(partial.name(), name);
            assert_eq!(partial.parse_error_kind(), ParseErrorKind::NoRulesMatch);
            assert_eq!(partial.to_owned(), partial);
        }
    }
}
