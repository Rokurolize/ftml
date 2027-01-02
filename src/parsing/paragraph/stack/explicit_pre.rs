/*
 * parsing/paragraph/stack/explicit_pre.rs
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

use super::*;

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ExplicitPreState {
    pub(crate) candidate: bool,
    pub(crate) suppress_dissolve: bool,
    pub(crate) dissolved_candidate: bool,
    pub(crate) started_line: bool,
    /// Set when a pre-list candidate is armed for a list that holds
    /// dissolving content (a native list, table or tabview at any
    /// depth). Live leaves a paragraph boundary in the enclosing run
    /// for such lists, so the lead dissolves even when prose follows
    /// the list and the tail-only candidate dissolve can no longer
    /// see the pair (refcorr363 di05/di10/dg28/di14-di17). Unlike the
    /// candidate flags this survives prose followers; it is reset at
    /// every explicit-list push and consumed by the stream-end scan
    /// in into_result/into_elements.
    pub(crate) dissolving_deep_pending: bool,
    /// True only for the page-root gather. At stream end live dissolves a
    /// plain prose lead before a plain explicit list at page root
    /// (refcorr352 v01/v05/x07/x14), but keeps it inside block bodies
    /// (blockquote/div bodies run their own gathers, where the plain-lead
    /// guard below applies).
    pub(crate) page_root: bool,
}

impl ExplicitPreState {
    pub(crate) fn suppress(&mut self) {
        self.suppress_dissolve = true;
    }

    pub(crate) fn clear_suppression(&mut self) {
        self.suppress_dissolve = false;
    }

    pub(crate) fn arm_formed(&mut self, started_line: bool) {
        self.candidate = true;
        self.started_line = started_line;
    }

    pub(crate) fn arm_dissolved(&mut self) {
        self.dissolved_candidate = true;
    }

    pub(crate) fn take_formed_for_dissolve(&mut self) -> bool {
        self.candidate = false;
        self.started_line = false;
        !self.suppress_dissolve
    }

    pub(crate) fn take_dissolved_for_dissolve(&mut self) -> bool {
        self.dissolved_candidate = false;
        !self.suppress_dissolve
    }

    pub(crate) fn clear_candidates(&mut self) {
        self.candidate = false;
        self.started_line = false;
        self.dissolved_candidate = false;
    }
}

fn is_unstyled_paragraph(container: &Container<'_>) -> bool {
    container.ctype() == ContainerType::Paragraph
        && !container.attributes().get().contains_key("style")
}

impl<'t> ParagraphStack<'t> {
    pub(super) fn wikidot_explicit_pre_dissolver(
        element: &Element<'_>,
        attached: bool,
    ) -> bool {
        // d4-46 (b): frame boundaries (note close) do not dissolve the
        // pre-list paragraph; the close only ends the frame.
        if matches!(
            element,
            Element::Partial(
                PartialElement::WikidotBlockOpen(_)
                    | PartialElement::WikidotBlockClose(_)
                    | PartialElement::WikidotCollapsibleTail(_)
                    | PartialElement::WikidotCollapsibleHeadingEnd
            )
        ) {
            return false;
        }
        if !attached {
            return match element {
                Element::List {
                    wikidot_explicit_block: true,
                    ..
                }
                | Element::TabView(_) => true,
                Element::Table(table) => table.table_type == TableType::Simple,
                _ => false,
            };
        }
        match element {
            Element::List {
                wikidot_explicit_block: false,
                ..
            }
            | Element::Code(_) => false,
            Element::Table(table) => table.table_type == TableType::Simple,
            _ => true,
        }
    }

    pub(super) fn wikidot_dissolve_explicit_pre_candidate(
        &mut self,
        from_block_follower: bool,
    ) {
        if !self.explicit_pre.take_formed_for_dissolve() {
            return;
        }
        let len = self.finished.len();
        if len < 2 {
            return;
        }
        let paragraph_index = if matches!(self.finished[len - 1], Element::LineBreak) {
            if len < 3 {
                return;
            }
            len - 3
        } else {
            len - 2
        };
        if !matches!(
            self.finished.get(paragraph_index),
            Some(Element::Container(container))
                if is_unstyled_paragraph(container)
        ) || !matches!(
            self.finished.get(paragraph_index + 1),
            Some(Element::List {
                wikidot_explicit_block: true,
                ..
            })
        ) {
            return;
        }
        if let Some(Element::Container(container)) = self.finished.get(paragraph_index)
            && (paragraph_is_only_quote_residue(container)
                || (!container.elements().is_empty()
                    && container.elements().iter().all(|el| {
                        matches!(el, Element::FootnoteBlock { .. } | Element::LineBreak)
                    })))
        {
            return;
        }
        // d446-neighbors: when the list's items hold a div/note/block-quote/
        // heading/code/collapsible/rule, live keeps the pre-list paragraph
        // even at stream end (w3-w6/w8/w12/w13); only plain, nested-list,
        // table, and tabview lists dissolve it at end (w1/w2/w7/w14).
        let list = self
            .finished
            .get(paragraph_index + 1)
            .expect("explicit list verified above");
        if Self::wikidot_list_holds_nondissolving_block(list) {
            return;
        }
        let is_plain_text_lead = matches!(
            self.finished.get(paragraph_index),
            Some(Element::Container(container))
                if !container.elements().is_empty()
                    && container.elements().iter().all(|el| {
                        match el {
                            Element::Text(t) => {
                                !t.starts_with('[')
                                    && !t.contains("**")
                                    && !t.contains("//")
                                    && !t.contains("__")
                                    && !t.contains("--")
                                    && !t.contains("{{")
                                    && !t.contains("^^")
                                    && !t.contains(",,")
                            }
                            Element::LineBreak => true,
                            _ => false,
                        }
                    })
                    && container
                        .elements()
                        .iter()
                        .any(|el| matches!(el, Element::Text(t) if !t.trim().is_empty()))
        );
        // Body gathers keep a plain prose lead before a plain bullet
        // list at stream end; the page-root gather dissolves it
        // (refcorr352 v01/v05/x07/x14/z04 vs the blockquote-body pin
        // in refcorr173).
        if !self.explicit_pre.page_root
            && !from_block_follower
            && let Element::List { ltype, items, .. } = list
            && *ltype == ListType::Bullet
            && is_plain_text_lead
            && !items.is_empty()
            && items.iter().all(|item| match item {
                ListItem::Elements {
                    elements,
                    attributes,
                } => {
                    attributes
                        .get()
                        .get("style")
                        .is_none_or(|v| !v.as_ref().starts_with("list-style: none"))
                        && !elements.iter().any(|el| matches!(el, Element::List { .. }))
                }
                ListItem::SubList { .. } => false,
            })
        {
            return;
        }
        let paragraph = self.finished.remove(paragraph_index);
        if let Element::Container(container) = paragraph {
            self.shift_wikidot_div_literal_run_before(paragraph_index);
            let elements: Vec<Element<'t>> = (*container).into();
            for (offset, element) in elements.into_iter().enumerate() {
                self.finished.insert(paragraph_index + offset, element);
            }
        }
    }

    /// Stream-end counterpart to `wikidot_dissolve_explicit_pre_candidate`
    /// for lists holding dissolving content (a native list, table or
    /// tabview at any depth): live leaves a paragraph boundary in the
    /// enclosing run for such a list, so its pre-list lead dissolves
    /// even when prose follows the list and the armed candidate was
    /// already consumed by a prose follower (refcorr363 di05/di10 and
    /// the span leads dg28/di14-di17). Applies the candidate dissolve's
    /// guards to every paragraph/list pair in `finished`, gated on the
    /// `dissolving_deep_pending` flag recorded when the candidate was
    /// armed, so unattached leads are never touched. Page-root gathers
    /// only: body gathers keep their existing candidate behavior for
    /// these lists.
    pub(super) fn wikidot_dissolve_explicit_pre_dissolving_pairs(&mut self) {
        if !self.explicit_pre.dissolving_deep_pending
            || self.explicit_pre.suppress_dissolve
            || !self.explicit_pre.page_root
        {
            return;
        }
        self.explicit_pre.dissolving_deep_pending = false;
        let mut index = 0;
        while index + 1 < self.finished.len() {
            let Some(elements) = self.wikidot_dissolving_pair_elements(index) else {
                index += 1;
                continue;
            };
            self.finished.remove(index);
            self.shift_wikidot_div_literal_run_before(index);
            for (offset, element) in elements.into_iter().enumerate() {
                self.finished.insert(index + offset, element);
            }
        }
    }

    fn wikidot_dissolving_pair_elements(&self, index: usize) -> Option<Vec<Element<'t>>> {
        let (
            Some(Element::Container(paragraph)),
            Some(
                list @ Element::List {
                    wikidot_explicit_block: true,
                    ..
                },
            ),
        ) = (self.finished.get(index), self.finished.get(index + 1))
        else {
            return None;
        };
        if !is_unstyled_paragraph(paragraph)
            || paragraph_is_only_quote_residue(paragraph)
            || (!paragraph.elements().is_empty()
                && paragraph.elements().iter().all(|el| {
                    matches!(el, Element::FootnoteBlock { .. } | Element::LineBreak)
                }))
            || Self::wikidot_list_holds_nondissolving_block(list)
            || !Self::wikidot_explicit_pre_list_holds_dissolving_content(list)
        {
            return None;
        }
        Some(paragraph.elements().to_vec())
    }

    /// The dissolved analog of `wikidot_dissolve_explicit_pre_candidate`:
    /// at page root live keeps a paragraph parked directly before an
    /// all-empty explicit list bare (`x<br><br>`), not only before a
    /// formed list. Only a trailing run of LineBreaks may follow the
    /// paragraph; any real content after the dissolved list keeps it
    /// wrapped. Body gathers suppress this, like the formed rule.
    pub(super) fn wikidot_dissolve_empty_list_pre_candidate(&mut self) {
        if !self.explicit_pre.take_dissolved_for_dissolve() {
            return;
        }
        let mut tail = self.finished.len();
        while tail > 0 && self.finished[tail - 1] == Element::LineBreak {
            tail -= 1;
        }
        if tail == self.finished.len() || tail == 0 {
            return;
        }
        let paragraph_index = tail - 1;
        if !matches!(
            self.finished.get(paragraph_index),
            Some(Element::Container(container))
                if is_unstyled_paragraph(container)
        ) {
            return;
        }
        if let Some(Element::Container(container)) = self.finished.get(paragraph_index)
            && paragraph_is_only_quote_residue(container)
        {
            return;
        }
        let paragraph = self.finished.remove(paragraph_index);
        if let Element::Container(container) = paragraph {
            self.shift_wikidot_div_literal_run_before(paragraph_index);
            let elements: Vec<Element<'t>> = (*container).into();
            for (offset, element) in elements.into_iter().enumerate() {
                self.finished.insert(paragraph_index + offset, element);
            }
        }
    }

    pub(super) fn wikidot_note_explicit_pre_candidate(&mut self, pre_attached: bool) {
        // Every explicit-list push closes the previous list's
        // deep-dissolve window; a new one opens only if this push arms
        // a candidate for a list holding dissolving content.
        self.explicit_pre.dissolving_deep_pending = false;
        if !self.wikidot
            || self.explicit_pre.suppress_dissolve
            || !pre_attached
            || self.finished.len() < 2
        {
            return;
        }
        let len = self.finished.len();
        if matches!(
            self.finished[len - 2],
            Element::Container(ref container)
                if container.ctype() == ContainerType::Paragraph
        ) {
            let holds_dissolving =
                Self::wikidot_explicit_pre_list_holds_dissolving_content(
                    &self.finished[len - 1],
                );
            self.explicit_pre.dissolving_deep_pending = holds_dissolving;
            self.explicit_pre
                .arm_formed(self.wikidot_run_started_at_line_start);
        }
    }

    pub(super) fn wikidot_clear_post_explicit_list_state(&mut self) {
        self.wikidot_bare_after_explicit_list = false;
        self.wikidot_scored_post_list_break = false;
        self.explicit_pre.clear_candidates();
        self.wikidot_post_empty_list_break = false;
    }

    fn wikidot_container_elements_if_type<'a>(
        element: &'a Element<'t>,
        ctype: ContainerType,
    ) -> Option<&'a [Element<'t>]> {
        let matches_type = matches!(
            element,
            Element::Container(container) if container.ctype() == ctype
        );
        let mut result = None;
        element.visit_child_slices(|elements| {
            result = result.or(matches_type.then_some(elements));
        });
        result
    }

    fn wikidot_list_item_element_slices<'a>(
        element: &'a Element<'t>,
    ) -> Vec<&'a [Element<'t>]> {
        let is_list = matches!(element, Element::List { .. });
        let mut slices = Vec::new();
        element.visit_child_slices(|elements| {
            slices.extend(is_list.then_some(elements));
        });
        slices
    }

    fn wikidot_note_holds_literal_list_text(elements: &[Element<'t>]) -> bool {
        let content = elements
            .iter()
            .filter(|element| {
                !matches!(element, Element::LineBreak | Element::LineBreaks(_))
            })
            .collect::<Vec<_>>();
        content.len() == 1
            && content.first().is_some_and(|element| {
                Self::wikidot_container_elements_if_type(
                    element,
                    ContainerType::Paragraph,
                )
                .is_some_and(|paragraph_elements| {
                    let literal_only = paragraph_elements.iter().all(|element| {
                        matches!(
                            element,
                            Element::Text(_)
                                | Element::LineBreak
                                | Element::LineBreaks(_)
                        )
                    });
                    let text = paragraph_elements
                        .iter()
                        .fold(String::new(), |mut text, element| {
                            if let Element::Text(part) = element {
                                text.push_str(part);
                            }
                            if matches!(
                                element,
                                Element::LineBreak | Element::LineBreaks(_)
                            ) {
                                text.push('\n');
                            }
                            text
                        })
                        .to_ascii_lowercase();
                    literal_only && (text.contains("[[ol_]]") || text.contains("[[ul_]]"))
                })
            })
    }

    fn wikidot_list_holds_only_literal_list_note(element: &Element<'t>) -> bool {
        let item_slices = Self::wikidot_list_item_element_slices(element);
        item_slices.len() == 1
            && item_slices.first().is_some_and(|elements| {
                let content = elements
                    .iter()
                    .filter(|element| {
                        !matches!(element, Element::LineBreak | Element::LineBreaks(_))
                    })
                    .collect::<Vec<_>>();
                content.len() == 1
                    && content.first().is_some_and(|element| {
                        Self::wikidot_container_elements_if_type(
                            element,
                            ContainerType::Note,
                        )
                        .is_some_and(|note_elements| {
                            Self::wikidot_note_holds_literal_list_text(note_elements)
                        })
                    })
            })
    }

    fn wikidot_post_list_blank_gap_break(&self) -> bool {
        let len = self.finished.len();
        len >= 2
            && matches!(self.finished.last(), Some(Element::LineBreak))
            && matches!(
                self.finished.get(len - 2),
                Some(
                    element @ Element::List {
                        wikidot_explicit_block: true,
                        attributes,
                        ..
                    }
                ) if attributes
                    .get()
                    .contains_key(crate::tree::WIKIDOT_POST_LIST_BLANK_GAP_MARKER)
                    && Self::wikidot_list_holds_only_literal_list_note(element)
            )
    }

    pub(super) fn wikidot_absorb_post_list_break_for_prose(&mut self, attached: bool) {
        if !self.wikidot {
            return;
        }
        let holds_dissolving = self
            .wikidot_explicit_pre_list()
            .is_some_and(Self::wikidot_explicit_pre_list_holds_dissolving_content);
        let dissolve = self.explicit_pre.candidate
            && !self.wikidot_explicit_pre_is_bold_marker()
            && self.wikidot_explicit_pre_is_plain_text()
            && !self.wikidot_explicit_pre_is_pair_marker()
            && self.wikidot_explicit_pre_is_sameline()
            && self.explicit_pre.started_line
            && holds_dissolving;
        if attached && !self.wikidot_post_list_blank_gap_break() {
            self.wikidot_pop_post_list_break();
        } else if matches!(
            self.wikidot_explicit_pre_list(),
            Some(Element::List {
                wikidot_unclosed: true,
                ..
            })
        ) {
            self.wikidot_pop_post_list_break();
            self.wikidot_bare_after_explicit_list = false;
        }
        if dissolve {
            self.wikidot_dissolve_explicit_pre_candidate(false);
        }
        self.explicit_pre.clear_candidates();
    }

    pub(super) fn wikidot_explicit_pre_paragraph(&self) -> Option<&Container<'t>> {
        let len = self.finished.len();
        let paragraph_index = if matches!(
            self.finished.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) {
            len.checked_sub(3)?
        } else {
            len.checked_sub(2)?
        };
        match self.finished.get(paragraph_index) {
            Some(Element::Container(container))
                if container.ctype() == ContainerType::Paragraph =>
            {
                Some(container)
            }
            _ => None,
        }
    }

    pub(super) fn wikidot_explicit_pre_list(&self) -> Option<&Element<'t>> {
        let len = self.finished.len();
        let list_index = if matches!(
            self.finished.last(),
            Some(Element::LineBreak | Element::LineBreaks(_))
        ) {
            len.checked_sub(2)?
        } else {
            len.checked_sub(1)?
        };
        match self.finished.get(list_index) {
            Some(
                element @ Element::List {
                    wikidot_explicit_block: true,
                    ..
                },
            ) => Some(element),
            _ => None,
        }
    }

    pub(super) fn wikidot_explicit_pre_is_sameline(&self) -> bool {
        self.wikidot_explicit_pre_paragraph()
            .is_some_and(|container| {
                container
                    .elements()
                    .iter()
                    .rev()
                    .find_map(|element| match element {
                        Element::Delayed(delayed) if delayed.is_suppression_seam() => {
                            None
                        }
                        Element::LineBreak | Element::LineBreaks(_) => Some(false),
                        _ => Some(true),
                    })
                    .unwrap_or(false)
            })
    }

    pub(super) fn wikidot_explicit_pre_is_bold_marker(&self) -> bool {
        self.wikidot_explicit_pre_paragraph()
            .is_some_and(|container| {
                paragraph_is_only_marker(container, "**")
                    || paragraph_starts_with_glued_bold_block(container)
            })
    }

    pub(super) fn wikidot_explicit_pre_is_plain_text(&self) -> bool {
        self.wikidot_explicit_pre_paragraph()
            .is_some_and(|container| {
                container.elements().iter().all(|element| match element {
                    Element::Text(_) | Element::Raw(_) => true,
                    Element::LineBreak | Element::LineBreaks(_) => true,
                    Element::Delayed(delayed) => delayed.is_suppression_seam(),
                    _ => false,
                })
            })
    }

    pub(super) fn wikidot_explicit_pre_is_pair_marker(&self) -> bool {
        self.wikidot_explicit_pre_paragraph()
            .is_some_and(|container| {
                let mut text = String::new();
                for element in container.elements() {
                    match element {
                        Element::Text(content) | Element::Raw(content) => {
                            text.push_str(content);
                        }
                        Element::LineBreak | Element::LineBreaks(_) => {}
                        Element::Delayed(delayed) if delayed.is_suppression_seam() => {}
                        _ => return false,
                    }
                }
                let trimmed = text.trim();
                !trimmed.is_empty()
                    && (trimmed == "@@"
                        || crate::parsing::inline_scope::format_open_marker(trimmed))
            })
    }

    pub(super) fn wikidot_explicit_pre_list_holds_dissolving_content(
        element: &Element<'_>,
    ) -> bool {
        let Element::List {
            wikidot_explicit_block: true,
            items,
            ..
        } = element
        else {
            return false;
        };
        items.iter().any(|item| match item {
            ListItem::Elements { elements, .. } => elements
                .iter()
                .any(Self::wikidot_element_holds_dissolving_content),
            ListItem::SubList { element } => {
                Self::wikidot_element_holds_dissolving_content(element)
            }
        })
    }

    pub(super) fn wikidot_element_holds_dissolving_content(
        element: &Element<'_>,
    ) -> bool {
        Self::wikidot_element_holds_dissolving_content_scoped(element, false)
    }

    fn wikidot_element_holds_dissolving_content_scoped(
        element: &Element<'_>,
        in_blockquote: bool,
    ) -> bool {
        match element {
            Element::List {
                wikidot_explicit_block: true,
                items,
                ..
            } => items.iter().any(|item| match item {
                ListItem::Elements { elements, .. } => elements
                    .iter()
                    .any(Self::wikidot_element_holds_dissolving_content),
                ListItem::SubList { element } => {
                    Self::wikidot_element_holds_dissolving_content(element)
                }
            }),
            Element::List { .. } | Element::Table(_) | Element::TabView(_) => true,
            Element::DefinitionList(_) => !in_blockquote,
            Element::Container(container) => {
                let in_blockquote =
                    in_blockquote || container.ctype() == ContainerType::Blockquote;
                container.elements().iter().any(|e| {
                    Self::wikidot_element_holds_dissolving_content_scoped(
                        e,
                        in_blockquote,
                    )
                })
            }
            Element::Anchor { elements, .. } => elements.iter().any(|e| {
                Self::wikidot_element_holds_dissolving_content_scoped(e, in_blockquote)
            }),
            Element::Color(color) => {
                let ColorElement { elements, .. } = color.as_ref();
                elements.iter().any(|e| {
                    Self::wikidot_element_holds_dissolving_content_scoped(
                        e,
                        in_blockquote,
                    )
                })
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn container(
        ctype: ContainerType,
        elements: Vec<Element<'static>>,
    ) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ctype,
            elements,
            AttributeMap::new(),
        )))
    }

    #[test]
    fn dissolving_content_deflist_scoping() {
        let deflist = Element::DefinitionList(Vec::new());
        // A bare deflist dissolves.
        assert!(ParagraphStack::wikidot_element_holds_dissolving_content(
            &deflist
        ));
        // A deflist inside a blockquote is shielded, however deep.
        assert!(!ParagraphStack::wikidot_element_holds_dissolving_content(
            &container(ContainerType::Blockquote, vec![deflist.clone()],),
        ));
        assert!(!ParagraphStack::wikidot_element_holds_dissolving_content(
            &container(
                ContainerType::Blockquote,
                vec![container(ContainerType::Div, vec![deflist.clone()])],
            ),
        ));
        // Other containers, colors, and anchors pass the scope through.
        assert!(ParagraphStack::wikidot_element_holds_dissolving_content(
            &container(ContainerType::Div, vec![deflist.clone()]),
        ));
        assert!(ParagraphStack::wikidot_element_holds_dissolving_content(
            &Element::Color(Box::new(ColorElement {
                color: std::borrow::Cow::Borrowed("red"),
                background: false,
                elements: vec![deflist.clone()],
                attributes: AttributeMap::new(),
            })),
        ));
        assert!(ParagraphStack::wikidot_element_holds_dissolving_content(
            &Element::Anchor {
                target: None,
                attributes: AttributeMap::new(),
                elements: Box::new(vec![deflist]),
            },
        ));
    }

    fn explicit_list(items: Vec<ListItem<'static>>) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(items),
            wikidot_explicit_block: true,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }
    }

    #[test]
    fn dissolve_formed_candidate_handles_short_and_sublist_shapes() {
        let mut stack = ParagraphStack::new_wikidot();
        stack.explicit_pre.arm_formed(false);
        stack.wikidot_dissolve_explicit_pre_candidate(false);
        assert!(!stack.explicit_pre.candidate);

        let mut stack = ParagraphStack::new_wikidot();
        stack.finished = vec![text!("x"), Element::LineBreak];
        stack.explicit_pre.arm_formed(false);
        stack.wikidot_dissolve_explicit_pre_candidate(false);
        assert_eq!(stack.finished, vec![text!("x"), Element::LineBreak]);

        let mut stack = ParagraphStack::new_wikidot();
        let paragraph = container(ContainerType::Paragraph, vec![text!("lead")]);
        let list = explicit_list(vec![ListItem::SubList {
            element: Box::new(text!("x")),
        }]);
        stack.finished = vec![paragraph, list.clone(), Element::LineBreak];
        stack.explicit_pre.arm_formed(false);
        stack.wikidot_dissolve_explicit_pre_candidate(false);
        assert_eq!(
            stack.finished,
            vec![text!("lead"), list, Element::LineBreak],
        );
    }

    #[test]
    fn dissolve_empty_list_candidate_rejects_non_paragraph_and_quote_residue() {
        let mut stack = ParagraphStack::new_wikidot();
        stack.wikidot_dissolve_empty_list_pre_candidate();
        assert!(stack.finished.is_empty());

        let mut stack = ParagraphStack::new_wikidot();
        stack.finished = vec![text!("x"), Element::LineBreak];
        stack.explicit_pre.arm_dissolved();
        stack.wikidot_dissolve_empty_list_pre_candidate();
        assert_eq!(stack.finished, vec![text!("x"), Element::LineBreak]);

        let mut stack = ParagraphStack::new_wikidot();
        let residue = container(ContainerType::Paragraph, vec![text!(">")]);
        stack.finished = vec![residue.clone(), Element::LineBreak];
        stack.explicit_pre.arm_dissolved();
        stack.wikidot_dissolve_empty_list_pre_candidate();
        assert_eq!(stack.finished, vec![residue, Element::LineBreak]);
    }

    #[test]
    fn dissolve_empty_list_candidate_flattens_paragraph_before_trailing_breaks() {
        let mut stack = ParagraphStack::new_wikidot();
        stack.finished = vec![
            container(ContainerType::Paragraph, vec![text!("lead")]),
            Element::LineBreak,
            Element::LineBreak,
        ];
        stack.explicit_pre.arm_dissolved();

        stack.wikidot_dissolve_empty_list_pre_candidate();

        assert_eq!(
            stack.finished,
            vec![text!("lead"), Element::LineBreak, Element::LineBreak]
        );
    }

    #[test]
    fn dissolve_empty_list_candidate_respects_suppression() {
        let mut stack = ParagraphStack::new_wikidot();
        let paragraph = container(ContainerType::Paragraph, vec![text!("lead")]);
        stack.finished = vec![paragraph.clone()];
        stack.explicit_pre.suppress();
        stack.wikidot_dissolve_empty_list_pre_candidate();
        assert_eq!(stack.finished, vec![paragraph]);
    }

    #[test]
    fn explicit_pre_predicates_reject_non_pair_marker_and_non_list() {
        let mut stack = ParagraphStack::new_wikidot();
        let paragraph =
            container(ContainerType::Paragraph, vec![Element::HorizontalRule]);
        let list = explicit_list(vec![ListItem::Elements {
            elements: Box::new(vec![text!("a")]),
            attributes: AttributeMap::new(),
        }]);
        stack.finished = vec![paragraph, list, Element::LineBreak];
        assert!(!stack.wikidot_explicit_pre_is_pair_marker());
        assert!(
            !ParagraphStack::wikidot_explicit_pre_list_holds_dissolving_content(
                &Element::LineBreak
            )
        );
    }

    #[test]
    fn dissolve_explicit_pre_dissolves_plain_bullet_list_at_page_root() {
        let mut stack = ParagraphStack::new_wikidot();
        stack.explicit_pre.page_root = true;
        let paragraph = container(ContainerType::Paragraph, vec![text!("lead")]);
        let list = explicit_list(vec![ListItem::Elements {
            elements: Box::new(vec![text!("a")]),
            attributes: AttributeMap::new(),
        }]);
        stack.finished = vec![paragraph, list];
        stack.explicit_pre.arm_formed(false);
        stack.wikidot_dissolve_explicit_pre_candidate(false);
        assert!(matches!(stack.finished.first(), Some(Element::Text(_))));
    }
}
