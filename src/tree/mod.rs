/*
 * tree/mod.rs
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

pub mod attribute;

mod align;
mod anchor;
mod bibliography;
mod button;
mod clear_float;
mod clone;
mod code;
mod container;
mod content;
mod date;
mod definition_list;
mod element;
mod embed;
mod embed_video;
mod equation_order;
mod file_source;
mod gallery;
mod heading;
mod image_source;
mod link;
mod list;
mod module;
mod partial;
mod resource;
mod ruby;
mod social;
mod tab;
mod table;
mod tag;
mod traversal;
mod variables;

pub use self::align::*;
pub use self::anchor::*;
pub use self::attribute::{AttributeEntries, AttributeEntriesIter, AttributeMap};
pub use self::bibliography::*;
pub use self::button::*;
pub use self::clear_float::*;
pub use self::code::CodeBlock;
pub use self::container::*;
pub use self::content::*;
pub(crate) use self::date::date_format_within_limits;
pub use self::date::{DateItem, WIKIDOT_DEFAULT_DATE_FORMAT};
pub use self::definition_list::*;
pub use self::element::*;
pub use self::embed::*;
pub use self::embed_video::*;
pub(crate) use self::equation_order::wikidot_equation_order;
pub use self::file_source::*;
pub use self::gallery::*;
pub use self::heading::*;
pub use self::image_source::*;
pub use self::link::*;
pub use self::list::*;
pub use self::module::*;
pub use self::partial::*;
pub use self::resource::ResourceRef;
pub use self::ruby::*;
pub use self::social::*;
pub use self::tab::*;
pub use self::table::*;
pub use self::tag::*;
pub use self::variables::*;

use self::clone::{elements_lists_to_owned, elements_to_owned, string_to_owned};
pub(crate) use self::traversal::{
    element_requires_bounded_tree_stack, elements_require_bounded_tree_stack,
    on_bounded_tree_stack, run_on_bounded_tree_stack, tree_requires_bounded_tree_stack,
};
use crate::data::PageRef;
use crate::parsing::{ParseError, ParseOutcome};

pub(crate) const WIKIDOT_GENERATED_EMPTY_CLASS_MARKER: &str =
    "data-ftml-generated-empty-class";
/// Marks the empty blockquote runs live leaves behind after a tab eject so the
/// tree cleanup keeps them; stripped when rendered.
pub(crate) const WIKIDOT_EMPTY_QUOTE_MARKER: &str = "data-ftml-empty-quote";
/// Marks a simple table inside a blockquote that swallowed trailing scored
/// inline lines and the closing `</blockquote>` tag(s); value is the count of
/// unclosed blockquote levels. Stripped when rendered.
pub(crate) const WIKIDOT_UNCLOSED_BLOCKQUOTE_MARKER: &str =
    "data-ftml-unclosed-blockquote";
/// Marks a scored div whose body ends in an unscored explicit list crossed by
/// a pipe-table row-tail close, which live leaves unclosed along with the
/// list. Stripped when rendered.
pub(crate) const WIKIDOT_UNCLOSED_DIV_MARKER: &str = "data-ftml-unclosed-div";
/// Marks a renderer-synthesized tabview panel div rendered outside its
/// navset (Wikidot cross-segment tabview split). The attribute value is the
/// tabview panel index. Never emitted to output; the Wikidot HTML renderer
/// consumes it and writes the live-shaped bare panel div.
pub(crate) const WIKIDOT_TAB_PANEL_MARKER: &str = "data-ftml-tab-panel";
pub(crate) const WIKIDOT_TABVIEW_TAIL_MARKER: &str = "data-ftml-tabview-tail";
pub(crate) const WIKIDOT_FOOTNOTE_ATTRIBUTE_INJECTION_MARKER: &str =
    "data-ftml-footnote-attribute-injection";
pub(crate) const WIKIDOT_FOOTNOTE_ATTRIBUTE_INJECTION_SENTINEL: &str =
    "[!--ftml-footnote-attribute-injection--]]]";
/// Marks a blockquote whose closed numbered list crosses the quote boundary:
/// live's libtidy repair leaves a stray unclosed `<ul>` opener after the
/// quote. On the last body element only; stripped when rendered.
pub(crate) const WIKIDOT_QUOTE_LIST_REPAIR_MARKER: &str = "data-ftml-quote-list-repair";
pub(crate) const WIKIDOT_QUOTE_BLANK_ANCHOR_MARKER: &str = "data-ftml-quote-blank-anchor";
pub(crate) const WIKIDOT_QUOTE_EMPTY_EXPLICIT_LIST_MARKER: &str =
    "data-ftml-quote-empty-explicit-list";
/// Lists the attributes whose Wikidot head value evaluated to empty, so the
/// renderer emits `key=""` for them the way live does; stripped when rendered.
pub(crate) const WIKIDOT_EMPTY_VALUE_ATTRIBUTE_MARKER: &str = "data-ftml-empty-value";
pub(crate) const WIKIDOT_CENTERED_DIV_CLOSE_PARAGRAPH_MARKER: &str =
    "data-ftml-centered-div-close-paragraph";
pub(crate) const WIKIDOT_CENTERED_RUN_PARAGRAPH_MARKER: &str =
    "data-ftml-centered-run-paragraph";
pub(crate) const WIKIDOT_CENTER_MONO_LEADING_SPACE_MARKER: &str =
    "data-ftml-center-mono-leading-space";
/// Marks an empty paragraph whose source line held only discarded C0 controls;
/// live still builds the block. Stripped once inline-scope lowering has kept it.
pub(crate) const WIKIDOT_CONTROL_ONLY_PARAGRAPH_MARKER: &str =
    "data-ftml-control-only-paragraph";
pub(crate) const WIKIDOT_CONTROL_ONLY_LIST_ITEM_MARKER: &str =
    "data-ftml-control-only-list-item";
pub(crate) const WIKIDOT_FOOTNOTE_LITERAL_DIV_FORMAT_MARKER: &str =
    "data-ftml-footnote-literal-div-format";
pub(crate) const WIKIDOT_FOOTNOTE_BLANK_SPAN_MARKER: &str =
    "data-ftml-footnote-blank-span";
pub(crate) const WIKIDOT_SPAN_BORROWS_CLOSER_MARKER: &str =
    "data-ftml-span-borrows-closer";
pub(crate) const WIKIDOT_DEFINITION_TERM_NESTED_SPAN_MARKER: &str =
    "data-ftml-definition-term-nested-span";
/// Marks the paragraph that follows a line holding only empty raw spans, so the
/// footnote separator knows the visible projection starts at a block boundary.
pub(crate) const WIKIDOT_AFTER_EMPTY_RAW_MARKER: &str = "data-ftml-after-empty-raw";

/// Stands in for a label whose Wikidot head value evaluated to empty through
/// raw inline markup (which live renders as an empty label, unlike an authored
/// empty value that falls back to the default label). Never reaches output.
pub(crate) const WIKIDOT_EXPLICIT_EMPTY_LABEL_MARKER: &str = "\u{E002}";

pub(crate) fn wikidot_collapsible_label_text(text: Option<&str>, show: bool) -> &str {
    let default = if show {
        "+ show block"
    } else {
        "\u{2013} hide block"
    };
    if text == Some(WIKIDOT_EXPLICIT_EMPTY_LABEL_MARKER) {
        return "";
    }
    if text.is_some_and(|text| {
        text.split_once("[[[")
            .is_some_and(|(_, rest)| rest.contains("]]]"))
    }) {
        return "";
    }
    text.filter(|text| !text.is_empty() && *text != "0")
        .unwrap_or(default)
}

pub(crate) fn normalize_wikidot_collapsible_label(label: &str) -> String {
    let mut output = String::new();
    for character in label.chars() {
        match character {
            ' ' | '\u{00a0}' => output.push('\u{00a0}'),
            '\t' => output.push_str("\u{00a0}\u{00a0}\u{00a0}\u{00a0}"),
            '\n' | '\r' => output.push(' '),
            '\0'..='\u{001f}' | '\u{007f}' => {}
            _ => output.push(character),
        }
    }
    output
}

pub(crate) const WIKIDOT_TOC_COLLAPSIBLE_NBSP_MARKER: &str = "\u{E010}";

pub(crate) const WIKIDOT_HTML_SCOPE_ARTIFACT_MARKER: &str = "\u{E003}";
pub(crate) const WIKIDOT_HTML_LINE_BOUNDARY_MARKER: &str = "data-ftml-html-line-boundary";
pub(crate) const WIKIDOT_HTML_CODE_PLACEHOLDER_MARKER: &str =
    "data-ftml-html-code-placeholders";
pub(crate) const WIKIDOT_DIV_CROSSED_NOTE_EMPTY_MARKER: &str =
    "data-ftml-div-crossed-note-empty";
pub(crate) const WIKIDOT_COLLAPSIBLE_CROSSED_DIV_MARKER: &str =
    "data-ftml-collapsible-crossed-div";
pub(crate) const WIKIDOT_WS_MONO_VANISH_MARKER: &str = "data-ftml-ws-mono-vanish";
/// Marks a Wikidot heading whose line carries a dropped block closer (or an
/// ended collapsible head). The implicit label span is then produced by the
/// inline-scope lowering instead of the heading renderer. Stripped when rendered.
pub(crate) const WIKIDOT_HEADING_BARRIER_MARKER: &str = "data-ftml-heading-barrier";
pub(crate) const WIKIDOT_HEADING_REOPEN_MARKER: &str = "data-ftml-heading-reopen";
pub(crate) const WIKIDOT_HEADING_EMPTIED_MARKER: &str = "data-ftml-heading-emptied";
pub(crate) const WIKIDOT_HEADING_SWALLOWED_TOC_MARKER: &str =
    "data-ftml-heading-swallowed-toc";
/// Marks the first body paragraph after a collapsible head that ended a
/// heading line: the heading line ends there, so the body is an ordinary
/// paragraph chunk in live's output and must not be flattened into the
/// heading's trailing run. Consumed by inline-scope lowering, stripped when
/// rendered.
pub(crate) const WIKIDOT_HEADING_COLLAPSIBLE_BODY_MARKER: &str =
    "data-ftml-heading-collapsible-body";
pub(crate) const WIKIDOT_HEADING_COLLAPSIBLE_TAIL_MARKER: &str =
    "data-ftml-heading-collapsible-tail";
pub(crate) const WIKIDOT_HEADING_COLLAPSIBLE_TAIL_PARAGRAPH_MARKER: &str =
    "data-ftml-heading-collapsible-tail-paragraph";
pub(crate) const WIKIDOT_HEADING_COLLAPSIBLE_LINE_END_MARKER: &str =
    "data-ftml-heading-collapsible-line-end";
/// Marks a bold format pair that closed beyond an explicit list inside a span
/// body with a single newline then the span close: the after-list paragraph
/// materialises a bare break-only span segment (live's trailing `<span><br>`
/// after the list). Consumed by inline-scope lowering; never rendered (all
/// `data-ftml-*` keys are omitted by the HTML builder).
pub(crate) const WIKIDOT_SPAN_LIST_CLOSE_TAIL_BREAK_MARKER: &str =
    "data-ftml-span-list-close-tail-break";
pub(crate) const WIKIDOT_SPAN_LIST_CLOSE_TAIL_BARE_MARKER: &str =
    "data-ftml-span-list-close-tail-bare";
/// Sibling mark for the same close when the following span-content text
/// sits on the line after the close (exactly one intervening line break,
/// whitespace aside): the after-list paragraph keeps the scope's inline
/// run, renders bare inside the scope with an inserted leading break
/// (live `<span><br>\ny<br></span>`). Consumed by inline-scope lowering;
/// never rendered.
pub(crate) const WIKIDOT_SPAN_LIST_CLOSE_TAIL_LEAD_MARKER: &str =
    "data-ftml-span-list-close-tail-lead";
/// Fold sibling mark for the same close: the format pair's closer is
/// immediately followed by the enclosing span/size close (no newline
/// between them, pw90's frozen item-21 remainder). Live closes the scope
/// right after the pair's post-list segment, so that segment carries no
/// trailing break (`<span><strong>c</strong></span>`). Travels on the list
/// like the other spanin tails; root lowering suppresses the synthetic
/// post-list continuation break when it fires. Never rendered.
pub(crate) const WIKIDOT_SPAN_LIST_CLOSE_TAIL_FOLD_MARKER: &str =
    "data-ftml-span-list-close-tail-fold";
pub(crate) const WIKIDOT_SPAN_LIST_CLOSE_TAIL_BLANK_MARKER: &str =
    "data-ftml-span-list-close-tail-blank";
/// Marks an underline or strikethrough pair that closed beyond an explicit
/// list inside a Wikidot inline scope (`[[span]]`, `[[size]]`, `[[a]]`):
/// live carries its styling only up to the list (see
/// `mark_format_stop_at_list`). Consumed by inline-scope lowering;
/// never rendered.
pub(crate) const WIKIDOT_FORMAT_STOPS_AT_LIST_MARKER: &str =
    "data-ftml-format-stops-at-list";
pub(crate) const WIKIDOT_LIST_OPEN_ITEM_NO_NEWLINE: &str =
    "data-ftml-list-open-item-no-newline";
/// Marks an explicit-list item whose authored body carried a blank line after
/// the item's leading blank (which the list rule absorbs): live's stage-1
/// inline pairing stops at that paragraph break, so any format pair that
/// crosses the enclosing list is rejected wholesale. Consumed by
/// inline-scope lowering; the tree cleanup strips it before output.
pub(crate) const WIKIDOT_LIST_ITEM_BLANK_LINE_MARKER: &str =
    "data-ftml-list-item-blank-line";
pub(crate) const WIKIDOT_POST_LIST_BLANK_GAP_MARKER: &str =
    "data-ftml-post-list-blank-gap";
pub(crate) const WIKIDOT_LIST_POST_BLANK_GAP_MARKER: &str =
    "data-ftml-list-post-blank-gap";
pub(crate) const WIKIDOT_LIST_PIPE_ROW_SPAN_MARKER: &str = "data-ftml-list-pipe-row-span";
/// Marks an explicit list whose post-list tail content is preceded by source
/// whitespace (`[[/ul]] __ d`, or a leading space on the next line). Live's
/// inline pairing sees that pad, so a closer sitting at the first tail content
/// cannot close a symmetric format pair; FTML's paragraph gathering trims the
/// space before inline pairing, so the segment join carries the fact here.
/// Consumed by the inline-format join; never rendered (all `data-ftml-*` keys
/// are omitted by the HTML builder).
pub(crate) const WIKIDOT_IMPLIED_LIST_MARKER: &str = "data-ftml-implied-list";
pub(crate) const WIKIDOT_CROSSED_LIST: &str = "crossed";
/// Marks the last item of an explicit list whose opener was not the exact
/// lowercase `[[ul]]` / `[[ol]]`: Text_Wiki writes list tags only for the
/// lowercase names, so the supplied list stays open inside a `[[div]]` and
/// everything that follows it in the div body lands in that item. The mark
/// lives on the item, not the list, so list-level plainness checks in the
/// gather pipeline are unaffected. Consumed by the div settle pass in
/// `implied_list.rs`; never rendered (all `data-ftml-*` keys are omitted
/// by the HTML builder).
pub(crate) const WIKIDOT_NEVER_CLOSE_LIST_MARKER: &str = "data-ftml-never-close-list";
pub(crate) const WIKIDOT_LIST_TAIL_LEAD_SPACE_MARKER: &str =
    "data-ftml-list-tail-lead-space";
/// Marks the first pre-list segment of an inline format pair that was
/// segmented around an explicit list (the own-line opener of the pair sits on
/// a line of its own before the list). Live renders that leading chunk as a
/// paragraph chunk (`<p><fmt>…</fmt></p>`); lowering materialises that
/// paragraph (or, directly inside a list item body, unwraps it back to the
/// bare segment). Consumed by inline-scope lowering; never rendered (all
/// `data-ftml-*` keys are omitted by the HTML builder).
pub(crate) const WIKIDOT_BLOCK_CHUNK_PREFIX_MARKER: &str = "data-ftml-block-chunk-prefix";
/// Marks a simple-table cell whose first content is preceded by source
/// whitespace and is a `--`/`,,` marker. Live's pairing sees that pad, so the
/// marker cannot close a scope opened in an earlier cell. Consumed by
/// inline-format segment normalization; never rendered.
pub(crate) const WIKIDOT_CELL_EDGE_LEAD_MARKER: &str = "data-ftml-cell-edge-lead";
pub(crate) const WIKIDOT_CELL_INDENTED_CLOSER_BREAK_MARKER: &str =
    "data-ftml-cell-indented-closer-break";
pub(crate) const WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BREAK_MARKER: &str =
    "data-ftml-understrike-list-close-tail-break";
pub(crate) const WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BARE_MARKER: &str =
    "data-ftml-understrike-list-close-tail-bare";
/// Sibling mark for the same gap with the content on the line after the
/// close (exactly one intervening line break): the after-list paragraph
/// appends bare with an inserted leading break once the enclosing scopes
/// are retired (live `<br>\ny<br>` after the list). Consumed by
/// inline-scope lowering; never rendered.
pub(crate) const WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_LEAD_MARKER: &str =
    "data-ftml-understrike-list-close-tail-lead";
/// Marks the root paragraph that continues the line of an empty
/// `[[footnoteblock]]` after an explicit list (no blank line between them):
/// live renders that tail bare, with the block's own line break in front of
/// it, instead of wrapping it in a paragraph. Consumed by inline-scope
/// lowering; never rendered.
pub(crate) const WIKIDOT_EMPTY_FOOTNOTE_TAIL_BARE_MARKER: &str =
    "data-ftml-empty-footnote-tail-bare";
/// Marks a segmented format wrapper around explicit-list item content when
/// a span/size scope opened INSIDE that format pair and closes beyond the
/// list (strong-x family: `**[[span]]` over a list). Live nests that scope
/// inside the reopened format in the items (`<strong><span>x`), so lowering
/// applies the continuing scope inside the wrapper instead of wrapping the
/// whole wrapper. Consumed by inline-scope lowering; never rendered.
pub(crate) const WIKIDOT_FORMAT_LABEL_INSIDE_LIST_MARKER: &str =
    "data-ftml-format-label-inside-list";
/// Sibling marks for the inverse strong-x shape at the pair close: a
/// newline after the close (the next paragraph renders bare with a leading
/// break) or adjacent content text (the next paragraph renders bare with
/// no inserted leading break). Consumed by inline-scope lowering; never
/// rendered.
pub(crate) const WIKIDOT_FORMAT_LABEL_LIST_CLOSE_TAIL_BREAK_MARKER: &str =
    "data-ftml-format-label-list-close-tail-break";
pub(crate) const WIKIDOT_FORMAT_LABEL_LIST_CLOSE_TAIL_BARE_MARKER: &str =
    "data-ftml-format-label-list-close-tail-bare";
/// Fold shape: the stopped pair's post-list segment **has content**, so the
/// pair closed after content between the list and the close marker. Live
/// closes the enclosing scope right after the post-list segment (the
/// `__`/`--` marker position): the segment renders inside the scope, every-
/// thing after it outside (`<span>b</span>c<br>`). Consumed by inline-scope
/// lowering at the after-list paragraph; never rendered.
pub(crate) const WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_FOLD_MARKER: &str =
    "data-ftml-understrike-list-close-tail-fold";
/// Blank-gap companion for the stopped fold fallback: the gap after the
/// stopped pair's closer held a blank line (two line breaks or a paragraph
/// break past transparent tokens), so live drops the tail break that the
/// attached-gap fold keeps (`<span>b</span><ul>` vs `<span>b</span><br><ul>`)
/// and wraps a following content paragraph instead of leaving it bare.
/// Stamped alongside FOLD; consumed by inline-scope lowering; never rendered.
pub(crate) const WIKIDOT_UNDERSTRIKE_LIST_CLOSE_TAIL_BLANK_MARKER: &str =
    "data-ftml-understrike-list-close-tail-blank";
/// Internal marker on a Wikidot invalid-button `ContainerType::Hidden`
/// placeholder so inline parsing treats it as inline until post-parse lowering
/// hoists it into a post-Tidy `<div class="error-block">`. Never rendered.
pub(crate) const WIKIDOT_BUTTON_ERROR_MARKER: &str = "data-ftml-wikidot-button-error";
/// Internal marker on a Wikidot scored `[[div_]]` container so paragraph-stack
/// post-list break routing can distinguish it from unscored `[[div]]`. Stripped
/// before the syntax tree leaves parsing; never rendered.
pub(crate) const WIKIDOT_SCORED_DIV_MARKER: &str = "data-ftml-wikidot-scored-div";
use std::borrow::Cow;
use std::collections::HashSet;

#[derive(Deserialize, Debug, Default)]
#[serde(rename_all = "kebab-case")]
pub struct SyntaxTree<'t> {
    pub elements: Vec<Element<'t>>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub table_of_contents: Vec<Element<'t>>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub html_blocks: Vec<Cow<'t, str>>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub code_blocks: Vec<CodeBlock<'t>>,

    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub footnotes: Vec<Vec<Element<'t>>>,

    #[serde(default, skip_serializing_if = "Not::not")]
    pub needs_footnote_block: bool,

    #[serde(default, skip_serializing_if = "BibliographyList::is_empty")]
    pub bibliographies: BibliographyList<'t>,

    #[serde(skip)]
    pub wikitext_len: usize,
}

impl PartialEq for SyntaxTree<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.elements == other.elements
            && self.table_of_contents == other.table_of_contents
            && self.html_blocks == other.html_blocks
            && self.code_blocks == other.code_blocks
            && self.footnotes == other.footnotes
            && self.needs_footnote_block == other.needs_footnote_block
            && self.bibliographies == other.bibliographies
    }
}

impl Eq for SyntaxTree<'_> {}

impl serde::Serialize for SyntaxTree<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::{Serializer as _, ser::SerializeStruct};

        let mut field_count = 1;
        field_count += usize::from(!self.table_of_contents.is_empty());
        field_count += usize::from(!self.html_blocks.is_empty());
        field_count += usize::from(!self.code_blocks.is_empty());
        field_count += usize::from(!self.footnotes.is_empty());
        field_count += usize::from(self.needs_footnote_block);
        field_count += usize::from(!self.bibliographies.is_empty());

        let serializer = serde_stacker::Serializer::new(serializer);
        let mut state = serializer.serialize_struct("SyntaxTree", field_count)?;
        state.serialize_field("elements", &self.elements)?;
        if !self.table_of_contents.is_empty() {
            state.serialize_field("table-of-contents", &self.table_of_contents)?;
        }
        if !self.html_blocks.is_empty() {
            state.serialize_field("html-blocks", &self.html_blocks)?;
        }
        if !self.code_blocks.is_empty() {
            state.serialize_field("code-blocks", &self.code_blocks)?;
        }
        if !self.footnotes.is_empty() {
            state.serialize_field("footnotes", &self.footnotes)?;
        }
        if self.needs_footnote_block {
            state.serialize_field("needs-footnote-block", &self.needs_footnote_block)?;
        }
        if !self.bibliographies.is_empty() {
            state.serialize_field("bibliographies", &self.bibliographies)?;
        }
        state.end()
    }
}

impl<'t> Clone for SyntaxTree<'t> {
    fn clone(&self) -> Self {
        if tree_requires_bounded_tree_stack(self) {
            run_on_bounded_tree_stack("ftml-tree-clone", || self.clone_on_current_stack())
        } else {
            self.clone_on_current_stack()
        }
    }
}

/// One [`Element::Module`] occurrence returned by [`SyntaxTree::module_invocations`].
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct ModuleInvocationRef<'a> {
    pub id: crate::render::ModuleInvocationId,
    pub module: &'a Module<'a>,
    pub inside_footnote: bool,
    pub inside_bibliography: bool,
}

impl<'t> SyntaxTree<'t> {
    fn clone_on_current_stack(&self) -> Self {
        Self {
            elements: self.elements.clone(),
            table_of_contents: self.table_of_contents.clone(),
            html_blocks: self.html_blocks.clone(),
            code_blocks: self.code_blocks.clone(),
            footnotes: self.footnotes.clone(),
            needs_footnote_block: self.needs_footnote_block,
            bibliographies: self.bibliographies.clone(),
            wikitext_len: self.wikitext_len,
        }
    }

    pub(crate) fn from_element_result(
        elements: Vec<Element<'t>>,
        errors: Vec<ParseError>,
        (html_blocks, code_blocks): (Vec<Cow<'t, str>>, Vec<CodeBlock<'t>>),
        table_of_contents: Vec<Element<'t>>,
        (footnotes, needs_footnote_block): (Vec<Vec<Element<'t>>>, bool),
        bibliographies: BibliographyList<'t>,
        wikitext_len: usize,
    ) -> ParseOutcome<Self> {
        let tree = SyntaxTree {
            elements,
            table_of_contents,
            html_blocks,
            code_blocks,
            footnotes,
            needs_footnote_block,
            bibliographies,
            wikitext_len,
        };
        ParseOutcome::new(tree, errors)
    }

    pub fn to_owned(&self) -> SyntaxTree<'static> {
        if tree_requires_bounded_tree_stack(self) {
            run_on_bounded_tree_stack("ftml-tree-clone", || {
                self.to_owned_on_current_stack()
            })
        } else {
            self.to_owned_on_current_stack()
        }
    }

    fn to_owned_on_current_stack(&self) -> SyntaxTree<'static> {
        SyntaxTree {
            elements: elements_to_owned(&self.elements),
            table_of_contents: elements_to_owned(&self.table_of_contents),
            html_blocks: self
                .html_blocks
                .iter()
                .map(|html| string_to_owned(html))
                .collect(),
            code_blocks: self
                .code_blocks
                .iter()
                .map(|code| code.to_owned())
                .collect(),
            footnotes: elements_lists_to_owned(&self.footnotes),
            needs_footnote_block: self.needs_footnote_block,
            bibliographies: self.bibliographies.to_owned(),
            wikitext_len: self.wikitext_len,
        }
    }

    /// Collects the distinct internal page references rendered by this tree.
    ///
    /// The returned references retain their site and extra URL portions. Their
    /// order is the order of first appearance in the tree.
    pub fn page_references(&self) -> Vec<PageRef> {
        if tree_requires_bounded_tree_stack(self) {
            return run_on_bounded_tree_stack("ftml-page-references", || {
                self.page_references_on_current_stack()
            });
        }
        self.page_references_on_current_stack()
    }

    fn page_references_on_current_stack(&self) -> Vec<PageRef> {
        let mut references = Vec::new();
        let mut seen = HashSet::new();

        collect_page_references(&self.elements, &mut references, &mut seen);
        collect_page_references(&self.table_of_contents, &mut references, &mut seen);
        for footnote in &self.footnotes {
            collect_page_references(footnote, &mut references, &mut seen);
        }
        for bibliography in self.bibliographies.slice() {
            for (_, elements) in bibliography.slice() {
                collect_page_references(elements, &mut references, &mut seen);
            }
        }

        references
    }

    /// Collects the distinct user names rendered by this tree.
    ///
    /// Their order is the order of first appearance in the tree.
    pub fn user_references(&self) -> Vec<String> {
        if tree_requires_bounded_tree_stack(self) {
            return run_on_bounded_tree_stack("ftml-user-references", || {
                self.user_references_on_current_stack()
            });
        }
        self.user_references_on_current_stack()
    }

    fn user_references_on_current_stack(&self) -> Vec<String> {
        let mut references = Vec::new();
        let mut seen = HashSet::new();

        collect_user_references(&self.elements, &mut references, &mut seen);
        collect_user_references(&self.table_of_contents, &mut references, &mut seen);
        for footnote in &self.footnotes {
            collect_user_references(footnote, &mut references, &mut seen);
        }
        for bibliography in self.bibliographies.slice() {
            for (_, elements) in bibliography.slice() {
                collect_user_references(elements, &mut references, &mut seen);
            }
        }

        references
    }

    /// Collects every [`Element::Module`] invocation in exact HTML render
    /// traversal order for `layout`, with deterministic
    /// [`crate::render::ModuleInvocationId`] indices and enclosing
    /// footnote/bibliography flags.
    pub fn module_invocations(
        &self,
        layout: crate::layout::Layout,
    ) -> Vec<ModuleInvocationRef<'_>> {
        if tree_requires_bounded_tree_stack(self) {
            return run_on_bounded_tree_stack("ftml-module-invocations", || {
                self.module_invocations_on_current_stack(layout)
            });
        }
        self.module_invocations_on_current_stack(layout)
    }

    fn module_invocations_on_current_stack(
        &self,
        layout: crate::layout::Layout,
    ) -> Vec<ModuleInvocationRef<'_>> {
        let mut planner = ModuleInvocationPlanner {
            layout,
            footnotes: &self.footnotes,
            bibliographies: &self.bibliographies,
            table_of_contents: &self.table_of_contents,
            invocations: Vec::new(),
            bibliography_stack: Vec::new(),
            active_footnote_entries: Vec::new(),
            active_bibliography_blocks: Vec::new(),
            toc_planned: false,
        };
        planner.walk_elements(&self.elements, false, false);
        if self.needs_footnote_block {
            planner.footnote_block(&[], false);
        }
        planner.invocations
    }
}

struct ModuleInvocationPlanner<'a, 't> {
    layout: crate::layout::Layout,
    footnotes: &'a [Vec<Element<'t>>],
    bibliographies: &'a BibliographyList<'t>,
    table_of_contents: &'a [Element<'t>],
    invocations: Vec<ModuleInvocationRef<'a>>,
    bibliography_stack: Vec<&'a str>,
    active_footnote_entries: Vec<usize>,
    active_bibliography_blocks: Vec<usize>,
    toc_planned: bool,
}

impl ModuleInvocationPlanner<'_, '_> {
    fn enter_footnote_entry(&mut self, index: usize) -> bool {
        if self.active_footnote_entries.contains(&index) {
            false
        } else {
            self.active_footnote_entries.push(index);
            true
        }
    }

    fn exit_footnote_entry(&mut self, index: usize) {
        let popped = self.active_footnote_entries.pop();
        debug_assert_eq!(popped, Some(index));
    }

    fn enter_bibliography_block(&mut self, index: usize) -> bool {
        if self.active_bibliography_blocks.contains(&index) {
            false
        } else {
            self.active_bibliography_blocks.push(index);
            true
        }
    }

    fn exit_bibliography_block(&mut self, index: usize) {
        let popped = self.active_bibliography_blocks.pop();
        debug_assert_eq!(popped, Some(index));
    }
}

impl<'a, 't> ModuleInvocationPlanner<'a, 't> {
    fn push(
        &mut self,
        module: &'a Module<'t>,
        inside_footnote: bool,
        inside_bibliography: bool,
    ) {
        self.invocations.push(ModuleInvocationRef {
            id: crate::render::ModuleInvocationId(self.invocations.len()),
            module,
            inside_footnote,
            inside_bibliography,
        });
    }

    fn walk_elements(
        &mut self,
        elements: &'a [Element<'t>],
        inside_footnote: bool,
        inside_bibliography: bool,
    ) {
        let mut index = 0;
        while index < elements.len() {
            if self.layout.legacy()
                && let Element::BibliographyBlock {
                    index: bibliography_index,
                    ..
                } = &elements[index]
                && let Some(bibliography) = self
                    .bibliographies
                    .get_bibliography_opt(*bibliography_index)
            {
                let active = self.enter_bibliography_block(*bibliography_index);
                if active {
                    self.legacy_bibliography(bibliography, inside_footnote);
                }
                let trailing = active
                    && wikidot_bibliography_residual_crossing(bibliography)
                        .is_some_and(|crossing| {
                            matches!(
                                elements.get(index + 1),
                                Some(Element::Container(container))
                                    if container.ctype() == ContainerType::Paragraph
                                        && matches!(
                                            crossing,
                                            WikidotBibliographyResidualCrossing::OuterTable
                                                | WikidotBibliographyResidualCrossing::OuterList
                                        )
                            )
                        });
                index += 1;
                if trailing {
                    self.walk_element(&elements[index], inside_footnote, true);
                    index += 1;
                }
                if active {
                    self.exit_bibliography_block(*bibliography_index);
                }
                continue;
            }
            self.walk_element(&elements[index], inside_footnote, inside_bibliography);
            index += 1;
        }
    }

    fn walk_element(
        &mut self,
        element: &'a Element<'t>,
        inside_footnote: bool,
        inside_bibliography: bool,
    ) {
        match element {
            Element::Module(module) => {
                self.push(module, inside_footnote, inside_bibliography);
                if let Module::HostFragment(fragment) = module.as_ref() {
                    self.walk_elements(
                        &fragment.children,
                        inside_footnote,
                        inside_bibliography,
                    );
                }
            }
            Element::FootnoteBlock {
                hide,
                wikidot_wrappers,
                ..
            } if (self.layout.legacy() || !hide) && !self.footnotes.is_empty() => {
                self.footnote_block(wikidot_wrappers, inside_bibliography);
            }
            Element::BibliographyBlock { index, hide, .. }
                if self.layout.legacy() || !hide =>
            {
                if let Some(bibliography) =
                    self.bibliographies.get_bibliography_opt(*index)
                    && self.enter_bibliography_block(*index)
                {
                    if self.layout.legacy() {
                        self.legacy_bibliography(bibliography, inside_footnote);
                    } else {
                        self.direct_bibliography(bibliography.slice(), inside_footnote);
                    }
                    self.exit_bibliography_block(*index);
                }
            }
            Element::Footnote(reference) if !self.layout.legacy() => {
                let Some(index) = std::num::NonZeroUsize::new(reference.index) else {
                    return;
                };
                let Some(contents) = self.footnotes.get(index.get() - 1) else {
                    return;
                };
                let tooltip_text = !contents.iter().all(|element| {
                    !matches!(element, Element::Partial(_)) && element.paragraph_safe()
                });
                if tooltip_text || !self.enter_footnote_entry(index.get()) {
                    return;
                }
                self.walk_elements(contents, true, inside_bibliography);
                self.exit_footnote_entry(index.get());
            }
            Element::BibliographyCite { label, .. } if !self.layout.legacy() => {
                let label_str: &'a str = label;
                if self.bibliography_stack.contains(&label_str) {
                    return;
                }
                let Some((_, contents)) = self.bibliographies.get_reference(label) else {
                    return;
                };
                self.bibliography_stack.push(label_str);
                self.walk_elements(contents, inside_footnote, true);
                self.bibliography_stack.pop();
            }
            Element::TableOfContents { .. } if !self.toc_planned => {
                self.toc_planned = true;
                self.walk_elements(
                    self.table_of_contents,
                    inside_footnote,
                    inside_bibliography,
                );
            }
            Element::TableOfContents { .. } => {}
            Element::TabView(items) => {
                for item in items {
                    match item {
                        TabViewItem::Tab(tab) => {
                            self.walk_elements(
                                &tab.elements,
                                inside_footnote,
                                inside_bibliography,
                            );
                        }
                        TabViewItem::Remote(tab) if !self.layout.legacy() => {
                            self.walk_elements(
                                &tab.elements,
                                inside_footnote,
                                inside_bibliography,
                            );
                        }
                        TabViewItem::Remote(_) => {}
                        TabViewItem::Content(elements) => {
                            self.walk_elements(
                                elements,
                                inside_footnote,
                                inside_bibliography,
                            );
                        }
                    }
                }
            }
            Element::List { items, .. } => {
                for item in items.iter() {
                    match item {
                        ListItem::Elements { elements, .. } => {
                            for child in elements.iter() {
                                self.walk_element(
                                    child,
                                    inside_footnote,
                                    inside_bibliography,
                                );
                            }
                        }
                        ListItem::SubList { element } => {
                            self.walk_element(
                                element,
                                inside_footnote,
                                inside_bibliography,
                            );
                        }
                    }
                }
            }
            Element::Code(code) if self.layout.legacy() => {
                self.walk_elements(
                    &code.wikidot_block_open_elements,
                    inside_footnote,
                    inside_bibliography,
                );
            }
            Element::Collapsible(collapsible) => {
                if self.layout.legacy() {
                    self.walk_elements(
                        &collapsible.wikidot_block_open_elements,
                        inside_footnote,
                        inside_bibliography,
                    );
                }
                self.walk_elements(
                    &collapsible.elements,
                    inside_footnote,
                    inside_bibliography,
                );
            }
            Element::Math(math) if self.layout.legacy() => {
                let source = join_wikidot_math_source(&math.latex_source);
                if resolve_wikidot_math_environment(math.environment.as_deref(), &source)
                    .is_ok()
                {
                    self.walk_equation_open_elements(
                        &math.wikidot_block_open_elements,
                        inside_footnote,
                        inside_bibliography,
                    );
                }
            }
            Element::Partial(PartialElement::WikidotEquationNumber(_, open)) => {
                self.walk_equation_open_elements(
                    open,
                    inside_footnote,
                    inside_bibliography,
                );
            }
            _ => element.visit_child_slices(|children| {
                self.walk_elements(children, inside_footnote, inside_bibliography);
            }),
        }
    }

    fn walk_equation_open_elements(
        &mut self,
        open: &'a [Element<'t>],
        inside_footnote: bool,
        inside_bibliography: bool,
    ) {
        for element in open {
            if !matches!(element, Element::Anchor { .. }) {
                self.walk_element(element, inside_footnote, inside_bibliography);
            }
        }
    }

    fn footnote_block(
        &mut self,
        wrappers: &[BibliographyScopeWrapper<'t>],
        inside_bibliography: bool,
    ) {
        if !self.layout.legacy() {
            for (index, contents) in self.footnotes.iter().enumerate() {
                if self.enter_footnote_entry(index + 1) {
                    self.walk_elements(contents, true, inside_bibliography);
                    self.exit_footnote_entry(index + 1);
                }
            }
            return;
        }
        let tiers: Vec<Vec<FootnoteRenderTier>> = self
            .footnotes
            .iter()
            .map(|contents| {
                if wrappers.is_empty() {
                    wikidot_footnote_tiers(contents)
                } else {
                    vec![FootnoteRenderTier::InsideFooter; contents.len()]
                }
            })
            .collect();
        for (index, (contents, tiers)) in self.footnotes.iter().zip(&tiers).enumerate() {
            if !self.enter_footnote_entry(index + 1) {
                continue;
            }
            for tier in [
                FootnoteRenderTier::InsideFooter,
                FootnoteRenderTier::AfterFooter,
            ] {
                self.walk_footnote_tier(contents, tiers, tier, inside_bibliography);
            }
            self.exit_footnote_entry(index + 1);
        }
        for (index, (contents, tiers)) in self.footnotes.iter().zip(&tiers).enumerate() {
            if self.enter_footnote_entry(index + 1) {
                self.walk_footnote_tier(
                    contents,
                    tiers,
                    FootnoteRenderTier::AfterFootnotesBox,
                    inside_bibliography,
                );
                self.exit_footnote_entry(index + 1);
            }
        }
    }

    fn walk_footnote_tier(
        &mut self,
        contents: &'a [Element<'t>],
        tiers: &[FootnoteRenderTier],
        tier: FootnoteRenderTier,
        inside_bibliography: bool,
    ) {
        for (index, element) in contents.iter().enumerate() {
            if tiers[index] == tier
                && !wikidot_footnote_empty_raw_shadow(contents, tiers, index, tier)
            {
                self.walk_element(element, true, inside_bibliography);
            }
        }
    }

    fn legacy_bibliography(
        &mut self,
        bibliography: &'a Bibliography<'t>,
        inside_footnote: bool,
    ) {
        self.walk_elements(
            bibliography.wikidot_block_open_elements(),
            inside_footnote,
            true,
        );
        for (label, elements) in bibliography.slice() {
            if !Bibliography::is_nested(label) {
                self.walk_elements(elements, inside_footnote, true);
            }
        }
    }

    fn direct_bibliography(
        &mut self,
        entries: &'a [(Cow<'t, str>, Vec<Element<'t>>)],
        inside_footnote: bool,
    ) {
        for (_, elements) in entries {
            self.walk_elements(elements, inside_footnote, true);
        }
    }
}

/// Math environments Wikidot accepts in `[[math type="..."]]` and in a
/// whole-body `\begin{...}...\end{...}`. `equation` is valid in the body
/// but an explicit `type="equation"` falls back to auto-detection.
pub(crate) const WIKIDOT_MATH_ENVIRONMENTS: &[&str] = &[
    "eqnarray",
    "align",
    "equation",
    "gather",
    "multline",
    "matrix",
    "pmatrix",
    "bmatrix",
    "Bmatrix",
    "vmatrix",
    "Vmatrix",
    "smallmatrix",
    "cases",
    "split",
    "gathered",
    "aligned",
    "alignedat",
    "alignat",
    "array",
    "subarray",
];

/// The environment for one Wikidot math block: either the valid `Ok` name
/// with its unwrapped body, or the rejected `Err` name shown in the error
/// block.
pub(crate) fn resolve_wikidot_math_environment(
    explicit: Option<&str>,
    source: &str,
) -> Result<(String, String), String> {
    if let Some((name, inner)) = whole_body_math_environment(source) {
        let canonical = name.replace('*', "");
        if WIKIDOT_MATH_ENVIRONMENTS.contains(&canonical.as_str()) {
            return Ok((canonical, inner.trim().to_owned()));
        }
        return Err(canonical);
    }
    if let Some(explicit) = explicit {
        let canonical = explicit.replace('*', "");
        if canonical == "equation" {
        } else if WIKIDOT_MATH_ENVIRONMENTS.contains(&canonical.as_str()) {
            return Ok((canonical, source.to_owned()));
        } else {
            return Err(canonical);
        }
    }
    if source.contains('&') || source.contains('\\') {
        Ok((str!("align"), source.to_owned()))
    } else {
        Ok((str!("equation"), source.to_owned()))
    }
}

pub(crate) fn whole_body_math_environment(source: &str) -> Option<(&str, &str)> {
    let rest = source.strip_prefix(r"\begin{")?;
    let brace = rest.find('}')?;
    let name = &rest[..brace];
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'*')
    {
        return None;
    }
    rest[brace + 1..]
        .strip_suffix(&format!("\\end{{{name}}}"))
        .map(|inner| (name, inner))
}

/// Join math body lines the way Wikidot does: every run of spaces, tabs
/// and newlines becomes one space. Other characters (including the
/// non-breaking space) are kept verbatim.
pub(crate) fn join_wikidot_math_source(source: &str) -> String {
    source
        .split([' ', '\t', '\n', '\r'])
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn collect_page_references(
    elements: &[Element<'_>],
    references: &mut Vec<PageRef>,
    seen: &mut HashSet<PageRef>,
) {
    for element in elements {
        if let Element::Link { link, .. } = element
            && let LinkLocation::Page(page) = link.as_ref()
            && seen.insert(page.clone())
        {
            references.push(page.clone());
        }

        element.visit_child_slices(|children| {
            collect_page_references(children, references, seen);
        });
    }
}

fn collect_user_references(
    elements: &[Element<'_>],
    references: &mut Vec<String>,
    seen: &mut HashSet<String>,
) {
    for element in elements {
        if let Element::User { name, .. } = element {
            let name = name.to_string();
            if seen.insert(name.clone()) {
                references.push(name);
            }
        }

        element.visit_child_slices(|children| {
            collect_user_references(children, references, seen);
        });
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod deep_stack_tests {
    use super::*;
    use crate::tree::{LinkLabel, LinkLocation, LinkType};
    use std::borrow::Cow;

    fn deep_container_tree(depth: usize) -> SyntaxTree<'static> {
        let leaf = Element::Container(Box::new(Container::new(
            ContainerType::Span,
            vec![
                Element::Link {
                    ltype: LinkType::Page,
                    link: Box::new(LinkLocation::Page(PageRef::page_only("deep-page"))),
                    label: Box::new(LinkLabel::Slug(Cow::Borrowed("deep-page"))),
                    target: None,
                },
                Element::User {
                    name: Box::new(Cow::Borrowed("deep-user")),
                    show_avatar: false,
                },
            ],
            AttributeMap::new(),
        )));
        let mut element = leaf;
        for _ in 0..depth {
            element = Element::Container(Box::new(Container::new(
                ContainerType::Div,
                vec![element],
                AttributeMap::new(),
            )));
        }
        SyntaxTree {
            elements: vec![element],
            wikitext_len: depth * 7 + 1,
            ..SyntaxTree::default()
        }
    }

    fn deep_list_tree(depth: usize) -> SyntaxTree<'static> {
        let mut element = Element::Container(Box::new(Container::new(
            ContainerType::Span,
            vec![
                Element::Link {
                    ltype: LinkType::Page,
                    link: Box::new(LinkLocation::Page(PageRef::page_only("deep-page"))),
                    label: Box::new(LinkLabel::Slug(Cow::Borrowed("deep-page"))),
                    target: None,
                },
                Element::User {
                    name: Box::new(Cow::Borrowed("deep-user")),
                    show_avatar: false,
                },
            ],
            AttributeMap::new(),
        )));
        for _ in 0..depth {
            element = Element::List {
                ltype: ListType::Bullet,
                attributes: AttributeMap::new(),
                wikidot_explicit_block: false,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: false,
                items: Box::new(vec![ListItem::SubList {
                    element: Box::new(element),
                }]),
            };
        }
        SyntaxTree {
            elements: vec![element],
            wikitext_len: depth * 8 + 1,
            ..SyntaxTree::default()
        }
    }

    #[test]
    fn syntax_tree_serialization_preserves_the_existing_json_shape() {
        let mut tree = SyntaxTree {
            wikitext_len: 999,
            ..SyntaxTree::default()
        };
        assert_eq!(
            serde_json::to_string(&tree).expect("serialize empty syntax tree"),
            r#"{"elements":[]}"#,
        );

        tree.needs_footnote_block = true;
        tree.html_blocks.push(Cow::Borrowed("<b>x</b>"));
        assert_eq!(
            serde_json::to_value(&tree).expect("serialize syntax tree fields"),
            serde_json::json!({
                "elements": [],
                "html-blocks": ["<b>x</b>"],
                "needs-footnote-block": true,
            }),
        );
    }

    #[test]
    fn deep_owned_clone_and_reference_scans_do_not_inherit_a_small_caller_stack() {
        const DEPTH: usize = 768;
        for tree in [deep_container_tree(DEPTH), deep_list_tree(DEPTH)] {
            std::thread::scope(|scope| {
                std::thread::Builder::new()
                    .name("ftml-small-tree-caller".to_owned())
                    .stack_size(256 * 1024)
                    .spawn_scoped(scope, || {
                        let serialized = serde_json::to_string(&tree)
                            .expect("deep tree must serialize on the small caller stack");
                        assert!(serialized.contains("deep-page"));
                        let cloned_tree = tree.clone();
                        assert_eq!(cloned_tree.elements.len(), 1);
                        let owned_tree = tree.to_owned();
                        assert_eq!(owned_tree.elements.len(), 1);
                        let owned_element = tree.elements[0].to_owned();
                        assert_eq!(
                            tree.page_references(),
                            [PageRef::page_only("deep-page")]
                        );
                        assert_eq!(tree.user_references(), ["deep-user"]);
                        drop(owned_element);
                        drop(owned_tree);
                        drop(cloned_tree);
                    })
                    .expect("start small tree caller")
                    .join()
                    .expect("deep tree operations must not overflow the caller stack");
            });
        }
    }
}

#[test]
fn borrowed_to_owned() {
    use std::mem;

    let tree_1: SyntaxTree<'_> = SyntaxTree::default();
    let tree_2: SyntaxTree<'static> = tree_1.to_owned();

    mem::drop(tree_1);

    let tree_3: SyntaxTree<'static> = tree_2.clone();

    mem::drop(tree_3);
}

#[test]
fn page_references_collect_nested_rendered_locations_once() {
    fn page_link(page: PageRef) -> Element<'static> {
        Element::Link {
            ltype: LinkType::Page,
            link: Box::new(LinkLocation::Page(page)),
            label: Box::new(LinkLabel::Slug(cow!("label"))),
            target: None,
        }
    }

    let nested = PageRef::page_only("nested#section");
    let footnote = PageRef::page_and_site("other-site", "footnote");
    let bibliography = PageRef::page_only("bibliography");
    let mut bibliography_list = BibliographyList::new();
    let mut bibliography_items = Bibliography::new();
    bibliography_items.add(cow!("source"), vec![page_link(bibliography.clone())]);
    bibliography_list.push(bibliography_items);

    let tree = SyntaxTree {
        elements: vec![
            Element::Container(Box::new(Container::new(
                ContainerType::Div,
                vec![page_link(nested.clone())],
                AttributeMap::new(),
            ))),
            page_link(nested.clone()),
            Element::Link {
                ltype: LinkType::Direct,
                link: Box::new(LinkLocation::Url(cow!("https://example.com"))),
                label: Box::new(LinkLabel::Text(cow!("external"))),
                target: None,
            },
        ],
        footnotes: vec![vec![page_link(footnote.clone())]],
        bibliographies: bibliography_list,
        ..SyntaxTree::default()
    };

    assert_eq!(tree.page_references(), vec![nested, footnote, bibliography],);
}

#[test]
fn user_references_collect_nested_names_once() {
    fn user(name: &'static str) -> Element<'static> {
        Element::User {
            name: Box::new(cow!(name)),
            show_avatar: false,
        }
    }

    let tree = SyntaxTree {
        elements: vec![
            Element::Container(Box::new(Container::new(
                ContainerType::Div,
                vec![user("SYSTEM")],
                AttributeMap::new(),
            ))),
            user("SYSTEM"),
        ],
        footnotes: vec![vec![user("account-name")]],
        ..SyntaxTree::default()
    };

    assert_eq!(tree.user_references(), ["SYSTEM", "account-name"]);
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum FootnoteRenderTier {
    InsideFooter,
    AfterFooter,
    AfterFootnotesBox,
}

impl FootnoteRenderTier {
    pub(crate) fn next(self) -> Self {
        match self {
            Self::InsideFooter => Self::AfterFooter,
            Self::AfterFooter | Self::AfterFootnotesBox => Self::AfterFootnotesBox,
        }
    }

    pub(crate) fn at_least_after_footer(self) -> Self {
        match self {
            Self::InsideFooter | Self::AfterFooter => Self::AfterFooter,
            Self::AfterFootnotesBox => Self::AfterFootnotesBox,
        }
    }
}

pub(crate) fn wikidot_footnote_empty_raw_shadow(
    contents: &[Element],
    tiers: &[FootnoteRenderTier],
    index: usize,
    tier: FootnoteRenderTier,
) -> bool {
    let Element::Container(container) = &contents[index] else {
        return false;
    };
    if container.ctype() != ContainerType::Paragraph || !container.elements().is_empty() {
        return false;
    }
    let next = contents.get(index + 1);
    let next_tier = tiers.get(index + 1);
    matches!(
        (next, next_tier),
        (Some(Element::Container(next)), Some(next_tier))
            if *next_tier == tier
                && next.ctype() == ContainerType::Paragraph
                && next
                    .attributes()
                    .get()
                    .contains_key(crate::tree::WIKIDOT_AFTER_EMPTY_RAW_MARKER)
    )
}

pub(crate) fn wikidot_footnote_separator_space(
    contents: &[Element],
    tiers: &[FootnoteRenderTier],
) -> bool {
    for (element, tier) in contents.iter().zip(tiers) {
        if *tier != FootnoteRenderTier::InsideFooter {
            continue;
        }
        match element {
            Element::LineBreak => return false,
            Element::Text(text) | Element::LiteralText(text) => {
                for character in text.chars() {
                    if character == '\n' {
                        return false;
                    }
                    if !matches!(character as u32, 0x00..=0x1a | 0x1c..=0x20) {
                        return true;
                    }
                }
            }
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph =>
            {
                if container
                    .attributes()
                    .get()
                    .contains_key(crate::tree::WIKIDOT_AFTER_EMPTY_RAW_MARKER)
                {
                    return false;
                }
                if !container.elements().is_empty() {
                    return true;
                }
            }
            _ => return true,
        }
    }
    false
}

pub(crate) fn wikidot_footnote_tiers(contents: &[Element]) -> Vec<FootnoteRenderTier> {
    let mut tiers = vec![FootnoteRenderTier::InsideFooter; contents.len()];
    let list_positions: Vec<usize> = contents
        .iter()
        .enumerate()
        .filter(|(_, element)| matches!(element, Element::List { .. }))
        .map(|(index, _)| index)
        .collect();
    let Some(frame_order) = list_positions
        .iter()
        .position(|&index| footnote_list_contains_frame(&contents[index]))
    else {
        return tiers;
    };
    let frame_index = list_positions[frame_order];
    let Element::List { items, .. } = &contents[frame_index] else {
        unreachable!();
    };
    let close_in_frame =
        items.len() == 1 || items.last().is_some_and(footnote_item_is_bare_marker);
    if close_in_frame {
        let mut tier = FootnoteRenderTier::InsideFooter;
        let mut preceding = FootnoteRenderTier::InsideFooter;
        for (index, element) in contents.iter().enumerate().skip(frame_index + 1) {
            if matches!(element, Element::List { .. }) {
                tier = tier.next();
                tiers[index] = tier;
                preceding = tier;
            } else {
                tiers[index] = preceding.at_least_after_footer();
            }
        }
    } else {
        let Some(&following_index) = list_positions.get(frame_order + 1) else {
            return tiers;
        };
        let mut tier = FootnoteRenderTier::InsideFooter;
        let mut preceding = FootnoteRenderTier::InsideFooter;
        for (index, element) in contents.iter().enumerate().skip(following_index + 1) {
            if let Element::List { items, .. } = element {
                if !footnote_list_is_all_bare(items) {
                    tier = tier.next();
                }
                tiers[index] = tier;
                preceding = tier;
            } else {
                tiers[index] = preceding.at_least_after_footer();
            }
        }
    }
    tiers
}

pub(crate) fn footnote_list_contains_frame(element: &Element) -> bool {
    let Element::List { items, .. } = element else {
        return false;
    };
    items.iter().any(|item| match item {
        ListItem::Elements { elements, .. } => footnote_elements_contain_frame(elements),
        ListItem::SubList { element } => footnote_element_contains_frame(element),
    })
}

pub(crate) fn footnote_element_contains_frame(element: &Element) -> bool {
    match element {
        Element::WikidotBlockFrame { .. } => true,
        Element::Container(container) => {
            footnote_elements_contain_frame(container.elements())
        }
        Element::List { items, .. } => items.iter().any(|item| match item {
            ListItem::Elements { elements, .. } => {
                footnote_elements_contain_frame(elements)
            }
            ListItem::SubList { element } => footnote_element_contains_frame(element),
        }),
        Element::Anchor { elements, .. } => footnote_elements_contain_frame(elements),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            footnote_elements_contain_frame(elements)
        }
        Element::Collapsible(collapsible) => {
            footnote_elements_contain_frame(&collapsible.elements)
        }
        Element::Include(include) => footnote_elements_contain_frame(&include.elements),
        _ => false,
    }
}

fn footnote_elements_contain_frame(elements: &[Element]) -> bool {
    elements.iter().any(footnote_element_contains_frame)
}

pub(crate) fn footnote_item_is_bare_marker(item: &ListItem) -> bool {
    let ListItem::Elements { elements, .. } = item else {
        return false;
    };
    elements.len() == 1
        && matches!(&elements[0], Element::Text(text) if text.as_ref() == "*" || text.as_ref() == "#")
}

fn footnote_list_is_all_bare(items: &[ListItem]) -> bool {
    !items.is_empty() && items.iter().all(footnote_item_is_bare_marker)
}

pub(crate) fn element_contains_outer_table(element: &Element<'_>) -> bool {
    match element {
        Element::Table(_) => true,
        Element::List { .. } => false,
        Element::Container(container) => {
            elements_contain_outer_table(container.elements())
        }
        Element::Collapsible(collapsible) => {
            elements_contain_outer_table(&collapsible.elements)
        }
        Element::Anchor { elements, .. } => elements_contain_outer_table(elements),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            elements_contain_outer_table(elements)
        }
        Element::DefinitionList(items) => items.iter().any(|item| {
            elements_contain_outer_table(&item.key_elements)
                || elements_contain_outer_table(&item.value_elements)
        }),
        Element::Partial(PartialElement::TableRow(row)) => row
            .cells
            .iter()
            .any(|cell| elements_contain_outer_table(&cell.elements)),
        Element::Partial(PartialElement::TableCell(cell)) => {
            elements_contain_outer_table(&cell.elements)
        }
        Element::Partial(PartialElement::ListItem(ListItem::Elements {
            elements,
            ..
        })) => elements_contain_outer_table(elements),
        Element::Partial(PartialElement::ListItem(ListItem::SubList { element })) => {
            element_contains_outer_table(element)
        }
        Element::Partial(PartialElement::WikidotFoster(elements)) => {
            elements_contain_outer_table(elements)
        }
        Element::Partial(PartialElement::Tab(tab)) => {
            elements_contain_outer_table(&tab.elements)
        }
        _ => false,
    }
}

pub(crate) fn element_contains_outer_list(element: &Element<'_>) -> bool {
    match element {
        Element::List { .. } => true,
        Element::Table(_) => false,
        Element::Container(container) => {
            elements_contain_outer_list(container.elements())
        }
        Element::Collapsible(collapsible) => {
            elements_contain_outer_list(&collapsible.elements)
        }
        Element::Anchor { elements, .. } => elements_contain_outer_list(elements),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            elements_contain_outer_list(elements)
        }
        Element::DefinitionList(items) => items.iter().any(|item| {
            elements_contain_outer_list(&item.key_elements)
                || elements_contain_outer_list(&item.value_elements)
        }),
        Element::Partial(PartialElement::TableRow(row)) => row
            .cells
            .iter()
            .any(|cell| elements_contain_outer_list(&cell.elements)),
        Element::Partial(PartialElement::TableCell(cell)) => {
            elements_contain_outer_list(&cell.elements)
        }
        Element::Partial(PartialElement::ListItem(ListItem::Elements {
            elements,
            ..
        })) => elements_contain_outer_list(elements),
        Element::Partial(PartialElement::ListItem(ListItem::SubList { element })) => {
            element_contains_outer_list(element)
        }
        Element::Partial(PartialElement::WikidotFoster(elements)) => {
            elements_contain_outer_list(elements)
        }
        Element::Partial(PartialElement::Tab(tab)) => {
            elements_contain_outer_list(&tab.elements)
        }
        _ => false,
    }
}

pub(crate) fn elements_contain_outer_table(elements: &[Element<'_>]) -> bool {
    elements.iter().any(element_contains_outer_table)
}

pub(crate) fn elements_contain_outer_list(elements: &[Element<'_>]) -> bool {
    elements.iter().any(element_contains_outer_list)
}

/// Which outer structure the bibliography residual spans (table vs list). Used to
/// place the following paragraph like live: inside `bibitems` after the table, or
/// after `</div>` when the crossing is a list.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum WikidotBibliographyResidualCrossing {
    OuterTable,
    OuterList,
}

pub(crate) fn wikidot_bibliography_residual_crossing(
    bibliography: &Bibliography,
) -> Option<WikidotBibliographyResidualCrossing> {
    let (label, elements) = bibliography.slice().last()?;
    if !Bibliography::is_residual(label) {
        return None;
    }
    if elements_contain_outer_table(elements) {
        return Some(WikidotBibliographyResidualCrossing::OuterTable);
    }
    if elements_contain_outer_list(elements) {
        return Some(WikidotBibliographyResidualCrossing::OuterList);
    }
    None
}

#[cfg(test)]
mod targeted_tests {
    use super::*;

    #[test]
    fn collapsible_label_and_tree_equality_and_user_references() {
        assert_eq!(
            normalize_wikidot_collapsible_label("a\tb\nc\0d"),
            "a\u{00a0}\u{00a0}\u{00a0}\u{00a0}b cd",
        );
        let mut tree = SyntaxTree::default();
        let other = SyntaxTree {
            elements: vec![Element::Text(cow!("x"))],
            ..SyntaxTree::default()
        };
        assert_ne!(tree, other);
        tree.elements = other.elements.clone();
        assert_eq!(tree, other);
        tree.table_of_contents = vec![Element::Text(cow!("toc"))];
        assert_ne!(tree, other);
        tree = other.clone();
        tree.html_blocks = vec![cow!("html")];
        assert_ne!(tree, other);
        tree = other.clone();
        tree.code_blocks = vec![CodeBlock::default()];
        assert_ne!(tree, other);
        tree = other.clone();
        tree.footnotes = vec![vec![Element::Text(cow!("fn"))]];
        assert_ne!(tree, other);
        tree = other.clone();
        tree.needs_footnote_block = !other.needs_footnote_block;
        assert_ne!(tree, other);
        tree = other.clone();
        tree.bibliographies.push(Bibliography::new());
        assert_ne!(tree, other);

        let mut bibliography = Bibliography::new();
        bibliography.add(
            cow!("ref"),
            vec![Element::User {
                name: Box::new(cow!("ResolvedUser")),
                show_avatar: false,
            }],
        );
        let mut bibliographies = BibliographyList::new();
        bibliographies.push(bibliography);
        let tree = SyntaxTree {
            bibliographies,
            ..SyntaxTree::default()
        };
        assert_eq!(tree.user_references(), vec!["ResolvedUser".to_owned()]);
    }

    #[test]
    fn module_invocations_traverse_elements_footnotes_bibliographies_and_deep_trees() {
        use crate::render::ModuleInvocationId;

        let mut bib = Bibliography::new();
        bib.add(
            cow!("item1"),
            vec![Element::Module(Box::new(Module::Backlinks { page: None }))],
        );
        let _ = bib.add_nested(cow!("nested-item"));
        let mut bibliographies = BibliographyList::new();
        bibliographies.push(bib);

        let tree = SyntaxTree {
            elements: vec![
                Element::Module(Box::new(Module::Css {
                    arguments: vec![crate::tree::RawModuleArgument {
                        name: cow!("show"),
                        value: cow!("true"),
                    }],
                    body: cow!(".x{}"),
                    is_scss: false,
                })),
                Element::Module(Box::new(Module::rate())),
                Element::FootnoteBlock {
                    title: None,
                    hide: false,
                    wikidot_wrappers: Box::new(Vec::new()),
                    wikidot_inline_suffix: false,
                    wikidot_inline_prefix: false,
                    wikidot_tail_attached: false,
                    wikidot_head_attached: false,
                },
                Element::BibliographyBlock {
                    index: 0,
                    title: None,
                    hide: false,
                },
                Element::BibliographyBlock {
                    index: 7,
                    title: None,
                    hide: false,
                },
                Element::Container(Box::new(Container::new(
                    ContainerType::Div,
                    vec![Element::Module(Box::new(Module::Categories {
                        include_hidden: false,
                    }))],
                    AttributeMap::new(),
                ))),
            ],
            footnotes: vec![vec![Element::Module(Box::new(Module::Redirect {
                destination: Some(cow!("fn-dest")),
            }))]],
            needs_footnote_block: false,
            bibliographies,
            ..SyntaxTree::default()
        };

        let invocations = tree.module_invocations(crate::layout::Layout::Wikidot);
        assert_eq!(invocations.len(), 5);
        assert_eq!(invocations[0].id, ModuleInvocationId(0));
        assert!(matches!(invocations[0].module, Module::Css { .. }));
        assert!(!invocations[0].inside_footnote);
        assert!(!invocations[0].inside_bibliography);
        assert_eq!(invocations[1].id, ModuleInvocationId(1));
        assert!(matches!(invocations[1].module, Module::Rate { .. }));
        assert!(!invocations[1].inside_footnote);
        assert!(!invocations[1].inside_bibliography);
        assert_eq!(invocations[2].id, ModuleInvocationId(2));
        assert!(invocations[2].inside_footnote);
        assert!(!invocations[2].inside_bibliography);
        assert_eq!(invocations[3].id, ModuleInvocationId(3));
        assert!(!invocations[3].inside_footnote);
        assert!(invocations[3].inside_bibliography);
        assert_eq!(invocations[4].id, ModuleInvocationId(4));
        assert!(!invocations[4].inside_footnote);
        assert!(!invocations[4].inside_bibliography);

        let mut deep = Element::Module(Box::new(Module::rate()));
        for _ in 0..80 {
            deep = Element::Container(Box::new(Container::new(
                ContainerType::Div,
                vec![deep],
                AttributeMap::new(),
            )));
        }
        let deep_tree = SyntaxTree {
            elements: vec![deep],
            ..SyntaxTree::default()
        };
        let deep_invocations =
            deep_tree.module_invocations(crate::layout::Layout::Wikidot);
        assert_eq!(deep_invocations.len(), 1);
        assert_eq!(deep_invocations[0].id, ModuleInvocationId(0));
    }

    #[test]
    fn module_invocations_cycle_guard_terminates_on_self_referencing_tables() {
        use crate::layout::Layout;
        use crate::render::ModuleInvocationId;

        let footnote_block = Element::FootnoteBlock {
            title: None,
            hide: false,
            wikidot_wrappers: Box::new(Vec::new()),
            wikidot_inline_suffix: false,
            wikidot_inline_prefix: false,
            wikidot_tail_attached: false,
            wikidot_head_attached: false,
        };
        let tree = SyntaxTree {
            elements: vec![footnote_block.clone()],
            footnotes: vec![vec![
                Element::Module(Box::new(Module::rate())),
                footnote_block,
            ]],
            ..SyntaxTree::default()
        };
        let invocations = tree.module_invocations(Layout::Wikidot);
        assert_eq!(invocations.len(), 1);
        assert_eq!(invocations[0].id, ModuleInvocationId(0));
        assert!(invocations[0].inside_footnote);

        let mut bib = Bibliography::new();
        bib.add(
            cow!("ref0"),
            vec![
                Element::Module(Box::new(Module::Backlinks { page: None })),
                Element::BibliographyBlock {
                    index: 0,
                    title: None,
                    hide: false,
                },
            ],
        );
        let mut bibliographies = BibliographyList::new();
        bibliographies.push(bib);
        let tree = SyntaxTree {
            elements: vec![Element::BibliographyBlock {
                index: 0,
                title: None,
                hide: false,
            }],
            bibliographies,
            ..SyntaxTree::default()
        };
        for layout in [Layout::Wikidot, Layout::Wikijump] {
            let invocations = tree.module_invocations(layout);
            assert_eq!(invocations.len(), 1, "{layout:?}");
            assert_eq!(invocations[0].id, ModuleInvocationId(0));
            assert!(invocations[0].inside_bibliography);
        }
    }
}
