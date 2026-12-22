/*
 * parsing/rule/impls/block/kind.rs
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

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum BlockKind {
    AlignCenter,
    AlignJustify,
    AlignLeft,
    AlignRight,
    Anchor,
    Audio,
    Bibcite,
    Bibliography,
    Blockquote,
    Bold,
    Button,
    Char,
    Checkbox,
    Code,
    Collapsible,
    Date,
    Del,
    Div,
    Embed,
    EmbedAudio,
    EmbedVideo,
    EquationRef,
    File,
    Footnote,
    FootnoteBlock,
    Form,
    Gallery,
    Hidden,
    Html,
    IfCategory,
    Iframe,
    IfTags,
    Image,
    IncludeElements,
    IncludeWikidot,
    Ins,
    Invisible,
    Italics,
    Later,
    Lines,
    ListUnordered,
    ListOrdered,
    ListItem,
    Mark,
    Math,
    Module,
    Monospace,
    Note,
    Paragraph,
    Radio,
    Raw,
    Ruby,
    RubyText,
    RubyShort,
    Size,
    Social,
    Span,
    Strikethrough,
    Subscript,
    Superscript,
    Table,
    TableRow,
    TableCellRegular,
    TableCellHeader,
    TableCellBody,
    TabView,
    Tab,
    Target,
    TableOfContents,
    Underline,
    User,
    Video,
    #[cfg(test)]
    TestCustom,
}

impl BlockKind {
    #[cfg(test)]
    pub(crate) const fn canonical_name(self) -> &'static str {
        match self {
            BlockKind::AlignCenter => "block-align-center",
            BlockKind::AlignJustify => "block-align-justify",
            BlockKind::AlignLeft => "block-align-left",
            BlockKind::AlignRight => "block-align-right",
            BlockKind::Anchor => "block-anchor",
            BlockKind::Audio => "block-audio",
            BlockKind::Bibcite => "block-bibcite",
            BlockKind::Bibliography => "block-bibliography",
            BlockKind::Blockquote => "block-blockquote",
            BlockKind::Bold => "block-bold",
            BlockKind::Button => "block-button",
            BlockKind::Char => "block-char",
            BlockKind::Checkbox => "block-checkbox",
            BlockKind::Code => "block-code",
            BlockKind::Collapsible => "block-collapsible",
            BlockKind::Date => "block-date",
            BlockKind::Del => "block-del",
            BlockKind::Div => "block-div",
            BlockKind::Embed => "block-embed",
            BlockKind::EmbedAudio => "block-embed-audio",
            BlockKind::EmbedVideo => "block-embedvideo",
            BlockKind::EquationRef => "block-equation-ref",
            BlockKind::File => "block-file",
            BlockKind::Footnote => "block-footnote",
            BlockKind::FootnoteBlock => "block-footnote-block",
            BlockKind::Form => "block-form",
            BlockKind::Gallery => "block-gallery",
            BlockKind::Hidden => "block-hidden",
            BlockKind::Html => "block-html",
            BlockKind::IfCategory => "block-ifcategory",
            BlockKind::Iframe => "block-iframe",
            BlockKind::IfTags => "block-iftags",
            BlockKind::Image => "block-image",
            BlockKind::IncludeElements => "block-include-elements",
            BlockKind::IncludeWikidot => "block-include",
            BlockKind::Ins => "block-ins",
            BlockKind::Invisible => "block-invisible",
            BlockKind::Italics => "block-italics",
            BlockKind::Later => "block-later",
            BlockKind::Lines => "block-lines",
            BlockKind::ListUnordered => "block-list-unordered",
            BlockKind::ListOrdered => "block-list-ordered",
            BlockKind::ListItem => "block-list-item",
            BlockKind::Mark => "block-mark",
            BlockKind::Math => "block-math",
            BlockKind::Module => "block-module",
            BlockKind::Monospace => "block-monospace",
            BlockKind::Note => "block-note",
            BlockKind::Paragraph => "block-paragraph",
            BlockKind::Radio => "block-radio",
            BlockKind::Raw => "block-raw",
            BlockKind::Ruby => "block-ruby",
            BlockKind::RubyText => "block-ruby-text",
            BlockKind::RubyShort => "block-ruby-short",
            BlockKind::Size => "block-size",
            BlockKind::Social => "block-social",
            BlockKind::Span => "block-span",
            BlockKind::Strikethrough => "block-strikethrough",
            BlockKind::Subscript => "block-subscript",
            BlockKind::Superscript => "block-superscript",
            BlockKind::Table => "block-table",
            BlockKind::TableRow => "block-table-row",
            BlockKind::TableCellRegular => "block-table-cell-regular",
            BlockKind::TableCellHeader => "block-table-cell-header",
            BlockKind::TableCellBody => "block-table-cell-body",
            BlockKind::TabView => "block-tabview",
            BlockKind::Tab => "block-tab",
            BlockKind::Target => "block-target",
            BlockKind::TableOfContents => "block-toc",
            BlockKind::Underline => "block-underline",
            BlockKind::User => "block-user",
            BlockKind::Video => "block-video",
            #[cfg(test)]
            BlockKind::TestCustom => "block-test-custom",
        }
    }
}

#[cfg(test)]
mod targeted_kind_tests {
    use super::*;

    #[test]
    fn block_kind_names_cover_cell_body_and_test_custom() {
        assert_eq!(
            BlockKind::TableCellBody.canonical_name(),
            "block-table-cell-body"
        );
        assert_eq!(BlockKind::TestCustom.canonical_name(), "block-test-custom");
    }
}
