/*
 * parsing/paragraph/scored_anchor.rs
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

/// #879 (`rc302-09/10/11`) & #884 (`rc303-12`):
/// - For an inner split scored `[[a_]]` wrapping an unsplit literal `[[a` opener,
///   preserve the `<br />` after the first `[[/a]]`, strip the trailing `<br />`
///   before the second `[[/a]]`, and unwrap the paragraph when at EOF (or glue
///   across a single `\n` after the second `[[/a]]`).
/// - For an unscored outer `[[a]]` with a scored inner `[[a_]]` whose distant
///   closer lands in a later paragraph across `\n\n`, unwrap that trailing
///   paragraph and drop its unmatched `InlineAnchorClose`.
pub(super) fn lower_wikidot_unsplit_and_distant_scored_anchors<'t>(
    elements: &mut Vec<Element<'t>>,
) {
    let mut saw_distant_scored_close = false;
    let mut i = 0;
    while i < elements.len() {
        if let Element::Container(c) = &mut elements[i]
            && c.ctype() == ContainerType::Paragraph
        {
            let p_elems = c.elements_mut();
            let mut distant_idx = None;
            for (idx, elem) in p_elems.iter_mut().enumerate() {
                if let Element::Partial(PartialElement::InlineAnchorOpen(attrs, _)) = elem
                    && attrs.remove("data-ftml-distant-scored-close").is_some()
                {
                    saw_distant_scored_close = true;
                    distant_idx = Some(idx);
                }
            }
            if let Some(d_idx) = distant_idx
                && p_elems[..d_idx].iter().any(is_anchor_open)
                && !p_elems[..d_idx].iter().any(is_anchor_close)
            {
                let mut hoisted_space = false;
                if d_idx > 0
                    && let Element::Text(prev) = &mut p_elems[d_idx - 1]
                {
                    let trimmed = prev.trim_end_matches(' ');
                    if trimmed.len() != prev.len() {
                        hoisted_space = true;
                        if trimmed.is_empty() {
                            p_elems.remove(d_idx - 1);
                        } else {
                            let len = trimmed.len();
                            prev.to_mut().truncate(len);
                        }
                    }
                }
                let insert_at = if hoisted_space
                    && d_idx > 0
                    && !matches!(p_elems.get(d_idx - 1), Some(Element::Text(_)))
                {
                    d_idx - 1
                } else {
                    d_idx
                };
                p_elems.insert(
                    insert_at,
                    Element::Partial(PartialElement::InlineAnchorClose(Box::new(
                        std::borrow::Cow::Borrowed("[[/a]]"),
                    ))),
                );
                if hoisted_space {
                    p_elems.insert(
                        insert_at + 1,
                        Element::Text(std::borrow::Cow::Borrowed(" ")),
                    );
                }
            }
            if let Some((open_idx, attrs)) =
                p_elems
                    .iter_mut()
                    .enumerate()
                    .find_map(|(idx, elem)| match elem {
                        Element::Partial(PartialElement::InlineAnchorOpen(attrs, _))
                            if attrs
                                .get()
                                .contains_key("data-ftml-unsplit-scored-anchor") =>
                        {
                            Some((idx, attrs))
                        }
                        _ => None,
                    })
            {
                attrs.remove("data-ftml-unsplit-scored-anchor");
                attrs
                    .remove(crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE);
                let mut open_pos = open_idx;
                if open_pos > 0 && matches!(p_elems[open_pos - 1], Element::LineBreak) {
                    p_elems.remove(open_pos - 1);
                    open_pos -= 1;
                }
                if open_pos > 0
                    && p_elems[..open_pos].iter().any(is_anchor_open)
                    && !p_elems[..open_pos].iter().any(is_anchor_close)
                {
                    p_elems.insert(
                        open_pos,
                        Element::Partial(PartialElement::InlineAnchorClose(Box::new(
                            std::borrow::Cow::Borrowed("[[/a]]"),
                        ))),
                    );
                    open_pos += 1;
                }
                if open_pos + 1 < p_elems.len()
                    && matches!(p_elems[open_pos + 1], Element::LineBreak)
                {
                    p_elems.remove(open_pos + 1);
                }
                if let Some(first_rel) = p_elems[open_pos + 1..]
                    .iter()
                    .position(|e| is_anchor_close(e))
                {
                    let first_close = open_pos + 1 + first_rel;
                    if let Some(second_rel) = p_elems[first_close + 1..]
                        .iter()
                        .position(|e| is_anchor_close(e))
                    {
                        let mut second_close = first_close + 1 + second_rel;
                        if second_close > first_close + 1
                            && matches!(p_elems[second_close - 1], Element::LineBreak)
                        {
                            p_elems.remove(second_close - 1);
                            second_close -= 1;
                        }
                        if second_close + 1 == p_elems.len() {
                            p_elems.remove(second_close);
                            let bare = std::mem::take(p_elems);
                            elements.remove(i);
                            let inserted = bare.len();
                            elements.splice(i..i, bare);
                            i += inserted;
                            continue;
                        } else {
                            p_elems.remove(second_close);
                            if second_close < p_elems.len()
                                && matches!(p_elems[second_close], Element::LineBreak)
                            {
                                p_elems.remove(second_close);
                            }
                        }
                    }
                }
            } else if saw_distant_scored_close
                && p_elems.last().is_some_and(is_anchor_close)
                && !p_elems
                    .split_last()
                    .is_some_and(|(_, init)| init.iter().any(is_anchor_open))
            {
                p_elems.pop();
                if matches!(p_elems.last(), Some(Element::LineBreak)) {
                    p_elems.pop();
                }
                saw_distant_scored_close = false;
                let bare = std::mem::take(p_elems);
                elements.remove(i);
                let inserted = bare.len();
                elements.splice(i..i, bare);
                i += inserted;
                continue;
            }
        }
        i += 1;
    }
}

pub(super) fn is_wikidot_scored_anchor_open(elem: &Element<'_>) -> bool {
    // Helper above uses `wikidot_list_ends_with_split_scored_anchor_tail`.
    matches!(
        elem,
        Element::Partial(PartialElement::InlineAnchorOpen(attrs, _))
            if attrs
                .get()
                .contains_key(crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE)
    )
}

pub(super) fn maybe_push_wikidot_split_scored_anchor_list_break<'r, 't>(
    parser: &Parser<'r, 't>,
    stack: &mut ParagraphStack<'t>,
    rule_start: usize,
) {
    if matches!(
        parser.current().token,
        Token::InputEnd | Token::ParagraphBreak
    ) {
        return;
    }
    let source = parser.full_text().inner();
    let cur_start = parser.current().span_start();
    let Some(span) = source.get(rule_start..cur_start) else {
        return;
    };
    if !(span.starts_with("* ") || span.starts_with("# ")) {
        return;
    }
    let Some(trimmed_span) = span
        .strip_suffix('\n')
        .or_else(|| (parser.current().token == Token::LineBreak).then_some(span))
    else {
        return;
    };
    if !matches!(
        parser.current().token,
        Token::Quote
            | Token::LeftBlock
            | Token::TripleDash
            | Token::BulletItem
            | Token::NumberedItem
    ) && wikidot_list_ends_with_split_scored_anchor_tail(trimmed_span)
        && !source
            .get(cur_start..)
            .is_some_and(|rest| rest.starts_with("\n\n"))
    {
        stack.push_element(Element::LineBreak, true);
    }
}

pub(super) fn wikidot_list_ends_with_split_scored_anchor_tail(span: &str) -> bool {
    let Some(before_close) = span.strip_suffix("[[/a]]") else {
        return false;
    };
    let Some(tail_body) = before_close.strip_suffix('\n') else {
        return false;
    };
    let Some(inner_close_pos) = tail_body.rfind("[[/a]]") else {
        return false;
    };
    let tail = &tail_body[inner_close_pos + 6..];
    if tail.trim().is_empty() || tail.contains("\n\n") {
        return false;
    }
    let before_inner_close = &tail_body[..inner_close_pos];
    let Some(outer_open_pos) = before_inner_close.rfind("[[a_") else {
        return false;
    };
    let inside = &before_inner_close[outer_open_pos + 4..];
    inside.contains("[[a ") || inside.contains("[[a]]")
}

pub(super) fn find_wikidot_scored_anchor_close(
    elements: &[Element<'_>],
    open_idx: usize,
) -> Option<usize> {
    if open_idx >= elements.len() || !is_wikidot_scored_anchor_open(&elements[open_idx]) {
        return None;
    }
    for (off, elem) in elements[open_idx + 1..].iter().enumerate() {
        if is_block_like_element(elem) {
            return None;
        }
        if matches!(elem, Element::Partial(PartialElement::InlineAnchorClose(_))) {
            return Some(open_idx + 1 + off);
        }
    }
    None
}

pub(super) fn ends_with_wikidot_scored_anchor(elements: &[Element<'_>]) -> bool {
    let [
        init @ ..,
        Element::Partial(PartialElement::InlineAnchorClose(_)),
    ] = elements
    else {
        return false;
    };
    for elem in init.iter().rev() {
        if is_block_like_element(elem)
            || matches!(elem, Element::Partial(PartialElement::InlineAnchorClose(_)))
        {
            return false;
        }
        if matches!(
            elem,
            Element::Partial(PartialElement::InlineAnchorOpen(_, _))
        ) {
            return is_wikidot_scored_anchor_open(elem);
        }
    }
    false
}

pub(super) fn starts_with_wikidot_scored_anchor(elements: &[Element<'_>]) -> bool {
    if elements.first().is_some_and(is_wikidot_scored_anchor_open) {
        return true;
    }
    if elements.len() == 1
        && let Element::Container(p) = &elements[0]
        && p.ctype() == ContainerType::Paragraph
    {
        return p
            .elements()
            .first()
            .is_some_and(is_wikidot_scored_anchor_open);
    }
    false
}

pub(super) fn strip_wikidot_scored_inline_markers(elements: &mut Vec<Element<'_>>) {
    let mut out = Vec::with_capacity(elements.len());
    for mut elem in elements.drain(..) {
        let stripped = match &mut elem {
            Element::Partial(PartialElement::InlineAnchorOpen(attrs, _)) => attrs
                .remove(crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE)
                .is_some(),
            Element::Partial(PartialElement::InlineSpanOpen(attrs, _, _)) => {
                attrs.remove("data-ftml-score-span").is_some()
            }
            _ => false,
        };
        if stripped {
            while matches!(
                out.last(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            ) {
                out.pop();
            }
        }
        out.push(elem);
    }
    *elements = out;
}

pub(super) fn trim_wikidot_scored_div_anchor_newlines<'t>(elements: &mut [Element<'t>]) {
    for elem in elements {
        if let Element::Text(text) = elem {
            let trimmed = text.trim_matches('\n');
            if trimmed.len() != text.len() {
                *text = std::borrow::Cow::Owned(trimmed.to_string());
            }
        }
    }
}

pub(super) fn unwrap_single_paragraph<'t>(
    mut elements: Vec<Element<'t>>,
) -> Vec<Element<'t>> {
    if elements.len() == 1
        && matches!(
            &elements[0],
            Element::Container(p) if p.ctype() == ContainerType::Paragraph
        )
        && let Element::Container(mut p) = elements.remove(0)
    {
        return std::mem::take(p.elements_mut());
    }
    elements
}

fn last_definition_list_item_mut<'e, 't>(
    element: &'e mut Element<'t>,
) -> Option<&'e mut crate::tree::DefinitionListItem<'t>> {
    match element {
        Element::DefinitionList(items) => items.last_mut(),
        _ => None,
    }
}

fn last_native_list_item_elements_mut<'e, 't>(
    element: &'e mut Element<'t>,
) -> Option<&'e mut Vec<Element<'t>>> {
    match element {
        Element::List {
            items,
            wikidot_explicit_block: false,
            ..
        } => items.last_mut().and_then(|item| match item {
            crate::tree::ListItem::Elements { elements, .. } => Some(elements.as_mut()),
            _ => None,
        }),
        _ => None,
    }
}

pub(super) fn align_literal_tags(
    alignment: crate::tree::Alignment,
) -> (&'static str, &'static str) {
    match alignment {
        crate::tree::Alignment::Center => ("[[=]]", "[[/=]]"),
        crate::tree::Alignment::Right => ("[[>]]", "[[/>]]"),
        crate::tree::Alignment::Left => ("[[<]]", "[[/<]]"),
        crate::tree::Alignment::Justify => ("[[==]]", "[[/==]]"),
    }
}

/// #868-#875 (`refcorr300` / `refcorr301`): Inside a legacy Wikidot blockquote,
/// scored `[[a_]]` triggers `bq_scored_join` across deflist/list continuations,
/// collapses `[[note]]`/`[[div]]`/`[[div_]]`/`[[=]]` opener newlines when
/// immediately followed by scored `[[a_]]`, scopes scored `[[a_]]` inside nested
/// `<div>`, and dissolves following align/tabview/native-list/deflist blocks
/// onto the scored anchor line (wrapping in `<p>` when preceded by inline text).
pub(super) fn lower_wikidot_blockquote_scored_anchor_joins<'t>(
    elements: &mut Vec<Element<'t>>,
    in_blockquote: bool,
) {
    for elem in elements.iter_mut() {
        if let Element::Container(c) = elem {
            match c.ctype() {
                ContainerType::Blockquote => {
                    lower_wikidot_blockquote_scored_anchor_joins(c.elements_mut(), true);
                }
                ContainerType::Div if in_blockquote => {
                    let inner = c.elements_mut();
                    if !starts_with_wikidot_scored_anchor(inner)
                        && inner.iter().any(is_wikidot_scored_anchor_open)
                        && !inner.iter().any(|e| {
                            is_block_like_element(e)
                                && !matches!(
                                    e,
                                    Element::Container(p)
                                        if p.ctype() == ContainerType::Paragraph
                                )
                        })
                    {
                        let mut flat = Vec::new();
                        for mut item in inner.drain(..) {
                            if let Element::Container(ref mut p) = item
                                && p.ctype() == ContainerType::Paragraph
                            {
                                flat.extend(std::mem::take(p.elements_mut()));
                            } else {
                                flat.push(item);
                            }
                        }
                        strip_wikidot_scored_inline_markers(&mut flat);
                        inner.push(Element::Container(Box::new(Container::new(
                            ContainerType::Paragraph,
                            flat,
                            AttributeMap::new(),
                        ))));
                    }
                }
                _ => {}
            }
        }
    }

    if !in_blockquote {
        return;
    }

    let mut i = 0;
    while i < elements.len() {
        // 1. DefinitionList + scored anchor / Paragraph continuation (rc300-01/02/05/08).
        if i + 1 < elements.len() {
            let close_idx = match elements.get(i) {
                Some(Element::DefinitionList(items)) if !items.is_empty() => {
                    find_wikidot_scored_anchor_close(&elements[i + 1..], 0)
                }
                _ => None,
            };
            if let Some(close_idx) = close_idx {
                let anchor: Vec<_> = elements.drain(i + 1..=i + 1 + close_idx).collect();
                let _ = elements
                    .get_mut(i)
                    .and_then(last_definition_list_item_mut)
                    .map_or((), |last| last.value_elements.extend(anchor));
                continue;
            }
            let (head, tail) = elements.split_at_mut(i + 1);
            if let Some(Element::DefinitionList(items)) = head.last_mut()
                && let Some(last) = items.last_mut()
                && ends_with_wikidot_scored_anchor(&last.value_elements)
                && let Some(Element::Container(p)) = tail.first_mut()
                && p.ctype() == ContainerType::Paragraph
            {
                let continuation = std::mem::take(p.elements_mut());
                last.value_elements.extend(continuation);
                elements.remove(i + 1);
                continue;
            }
        }

        // 2. Native List + scored anchor / Paragraph + same-type List (rc300-03/04/07).
        if i + 1 < elements.len() {
            let close_idx = match elements.get(i) {
                Some(Element::List {
                    items,
                    wikidot_explicit_block: false,
                    ..
                }) if matches!(
                    items.last(),
                    Some(crate::tree::ListItem::Elements { .. })
                ) =>
                {
                    find_wikidot_scored_anchor_close(&elements[i + 1..], 0)
                }
                _ => None,
            };
            if let Some(close_idx) = close_idx {
                let anchor: Vec<_> = elements.drain(i + 1..=i + 1 + close_idx).collect();
                let _ = elements
                    .get_mut(i)
                    .and_then(last_native_list_item_elements_mut)
                    .map_or((), |li_elems| li_elems.extend(anchor));
                continue;
            }
            let (head, tail) = elements.split_at_mut(i + 1);
            if let Some(Element::List {
                ltype,
                items,
                wikidot_explicit_block: false,
                ..
            }) = head.last_mut()
                && let Some(crate::tree::ListItem::Elements {
                    elements: li_elems, ..
                }) = items.last_mut()
                && ends_with_wikidot_scored_anchor(li_elems)
                && let Some(Element::Container(p)) = tail.first_mut()
                && p.ctype() == ContainerType::Paragraph
            {
                let continuation = std::mem::take(p.elements_mut());
                li_elems.extend(continuation);
                let next_items = match tail.get_mut(1) {
                    Some(Element::List {
                        ltype: next_type,
                        items: next_items,
                        wikidot_explicit_block: false,
                        ..
                    }) if *next_type == *ltype => Some(std::mem::take(next_items)),
                    _ => None,
                };
                if let Some(next_items) = next_items {
                    items.extend(*next_items);
                    elements.drain(i + 1..=i + 2);
                } else {
                    elements.remove(i + 1);
                }
                continue;
            }
        }

        // 3. `[[note]]` starting with scored anchor collapses literal inside `<p>` (rc300-11/12).
        if let Element::Container(note) = &elements[i]
            && note.ctype() == ContainerType::Note
            && note.attributes().get().is_empty()
            && starts_with_wikidot_scored_anchor(note.elements())
            && let Element::Container(mut note) = elements.remove(i)
        {
            let inner = unwrap_single_paragraph(std::mem::take(note.elements_mut()));
            let mut p_elems = Vec::with_capacity(inner.len() + 4);
            p_elems.push(Element::Text(std::borrow::Cow::Borrowed("[[note]]")));
            p_elems.extend(inner);
            p_elems.push(Element::Text(std::borrow::Cow::Borrowed("[[/note]]")));
            if i < elements.len() {
                if matches!(&elements[i], Element::LineBreak) {
                    p_elems.push(elements.remove(i));
                    while i < elements.len() && !is_block_like_element(&elements[i]) {
                        p_elems.push(elements.remove(i));
                    }
                } else if matches!(
                    &elements[i],
                    Element::Container(p) if p.ctype() == ContainerType::Paragraph
                ) && let Element::Container(mut p) = elements.remove(i)
                {
                    p_elems.push(Element::LineBreak);
                    p_elems.extend(std::mem::take(p.elements_mut()));
                } else if !is_block_like_element(&elements[i]) {
                    p_elems.push(Element::LineBreak);
                    while i < elements.len() && !is_block_like_element(&elements[i]) {
                        p_elems.push(elements.remove(i));
                    }
                }
            }
            strip_wikidot_scored_inline_markers(&mut p_elems);
            elements.insert(
                i,
                Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    p_elems,
                    AttributeMap::new(),
                ))),
            );
            i += 1;
            continue;
        }

        // 4. `[[div]]`/`[[div_]]`/`[[=]]`/`[[>]]`/`[[<]]`/`[[==]]` starting with
        // scored anchor collapses opener newline and stays literal (rc301-01/02/11).
        if let Element::Container(c) = &elements[i]
            && starts_with_wikidot_scored_anchor(c.elements())
        {
            let literal_tags = match c.ctype() {
                ContainerType::Div => {
                    let is_scored_div = c
                        .attributes()
                        .get()
                        .contains_key(crate::tree::WIKIDOT_SCORED_DIV_MARKER);
                    let only_internal_attrs =
                        c.attributes().get().len() == usize::from(is_scored_div);
                    if only_internal_attrs {
                        Some((
                            if is_scored_div { "[[div_]]" } else { "[[div]]" },
                            "[[/div]]",
                            is_scored_div,
                        ))
                    } else {
                        None
                    }
                }
                ContainerType::Align(alignment) => {
                    let (open, close) = align_literal_tags(alignment);
                    Some((open, close, false))
                }
                _ => None,
            };
            if let Some((open_tag, close_tag, trim_newlines)) = literal_tags
                && let Element::Container(mut c) = elements.remove(i)
            {
                let mut inner = unwrap_single_paragraph(std::mem::take(c.elements_mut()));
                if trim_newlines {
                    trim_wikidot_scored_div_anchor_newlines(&mut inner);
                }
                let mut replacement = Vec::with_capacity(inner.len() + 2);
                replacement.push(Element::Text(std::borrow::Cow::Borrowed(open_tag)));
                replacement.extend(inner);
                replacement.push(Element::Text(std::borrow::Cow::Borrowed(close_tag)));
                let inserted = replacement.len();
                elements.splice(i..i, replacement);
                i += inserted;
                continue;
            }
        }

        // 5. Scored anchor followed by Table(Advanced), Align, TabView, native List,
        // or DefinitionList (rc300-15, rc301-09/10/12/13/14/15/16).
        if let Some(close_idx) = find_wikidot_scored_anchor_close(elements, i)
            && close_idx + 1 < elements.len()
        {
            let mut prefix_start = i;
            while prefix_start > 0 && !is_block_like_element(&elements[prefix_start - 1])
            {
                prefix_start -= 1;
            }
            let has_inline_prefix = prefix_start < i
                && elements[prefix_start..i]
                    .iter()
                    .any(|e| !matches!(e, Element::LineBreak));

            let has_intervening_lb = close_idx + 2 < elements.len()
                && matches!(elements[close_idx + 1], Element::LineBreak);
            let next_idx = if has_intervening_lb {
                close_idx + 2
            } else {
                close_idx + 1
            };
            let is_adv_table = matches!(
                &elements[next_idx],
                Element::Table(t) if t.table_type == crate::tree::TableType::Advanced
            );
            if is_adv_table && has_inline_prefix {
                if has_intervening_lb {
                    elements.remove(close_idx + 1);
                }
                let mut p_elems: Vec<_> =
                    elements.drain(prefix_start..=close_idx).collect();
                strip_wikidot_scored_inline_markers(&mut p_elems);
                elements.insert(
                    prefix_start,
                    Element::Container(Box::new(Container::new(
                        ContainerType::Paragraph,
                        p_elems,
                        AttributeMap::new(),
                    ))),
                );
                i = prefix_start + 1;
                continue;
            }

            let next = std::mem::replace(&mut elements[next_idx], Element::LineBreak);
            let dissolved_tail: Option<Vec<Element<'t>>> = match next {
                Element::Container(mut c)
                    if let ContainerType::Align(alignment) = c.ctype()
                        && !starts_with_wikidot_scored_anchor(c.elements()) =>
                {
                    let (open_tag, close_tag) = align_literal_tags(alignment);
                    let inner = unwrap_single_paragraph(std::mem::take(c.elements_mut()));
                    let mut out = Vec::with_capacity(inner.len() + 4);
                    out.push(Element::Text(std::borrow::Cow::Borrowed(open_tag)));
                    out.push(Element::LineBreak);
                    out.extend(inner);
                    out.push(Element::LineBreak);
                    out.push(Element::Text(std::borrow::Cow::Borrowed(close_tag)));
                    Some(out)
                }
                Element::TabView(tabs) => {
                    let mut out = Vec::new();
                    out.push(Element::Text(std::borrow::Cow::Borrowed("[[tabview]]")));
                    out.push(Element::LineBreak);
                    for item in tabs {
                        match item {
                            crate::tree::TabViewItem::Tab(tab)
                            | crate::tree::TabViewItem::Remote(tab) => {
                                out.push(Element::Text(std::borrow::Cow::Owned(
                                    format!("[[tab {}]]", tab.label),
                                )));
                                out.push(Element::LineBreak);
                                out.extend(unwrap_single_paragraph(tab.elements));
                                out.push(Element::LineBreak);
                                out.push(Element::Text(std::borrow::Cow::Borrowed(
                                    "[[/tab]]",
                                )));
                                out.push(Element::LineBreak);
                            }
                            crate::tree::TabViewItem::Content(elems) => {
                                out.extend(elems);
                                out.push(Element::LineBreak);
                            }
                        }
                    }
                    out.push(Element::Text(std::borrow::Cow::Borrowed("[[/tabview]]")));
                    Some(out)
                }
                Element::List {
                    ltype,
                    items,
                    wikidot_explicit_block: false,
                    ..
                } => {
                    let marker = match ltype {
                        crate::tree::ListType::Bullet
                        | crate::tree::ListType::Generic => "* ",
                        crate::tree::ListType::Numbered => "# ",
                    };
                    let mut out = Vec::new();
                    for (idx, item) in items.into_iter().enumerate() {
                        if idx > 0 {
                            out.push(Element::LineBreak);
                        }
                        if let crate::tree::ListItem::Elements {
                            elements: li_elems,
                            ..
                        } = item
                        {
                            out.push(Element::Text(std::borrow::Cow::Borrowed(marker)));
                            out.extend(*li_elems);
                        }
                    }
                    Some(out)
                }
                Element::DefinitionList(items) => {
                    let mut out = Vec::new();
                    for (idx, item) in items.into_iter().enumerate() {
                        if idx > 0 {
                            out.push(Element::LineBreak);
                        }
                        out.push(Element::Text(std::borrow::Cow::Borrowed(": ")));
                        out.extend(item.key_elements);
                        out.push(Element::Text(std::borrow::Cow::Borrowed(" : ")));
                        out.extend(item.value_elements);
                    }
                    Some(out)
                }
                other => {
                    elements[next_idx] = other;
                    None
                }
            };

            if let Some(tail) = dissolved_tail {
                elements.remove(next_idx);
                if has_intervening_lb {
                    elements.remove(close_idx + 1);
                }
                if has_inline_prefix {
                    let mut p_elems: Vec<_> =
                        elements.drain(prefix_start..=close_idx).collect();
                    p_elems.extend(tail);
                    strip_wikidot_scored_inline_markers(&mut p_elems);
                    elements.insert(
                        prefix_start,
                        Element::Container(Box::new(Container::new(
                            ContainerType::Paragraph,
                            p_elems,
                            AttributeMap::new(),
                        ))),
                    );
                    i = prefix_start + 1;
                } else {
                    let inserted = tail.len();
                    let insert_at = close_idx + 1;
                    elements.splice(insert_at..insert_at, tail);
                    i = insert_at + inserted;
                }
                continue;
            }
        }

        i += 1;
    }
}

/// #859 (`refcorr297` / `refcorr298`): When a simple `||` pipe table is
/// immediately followed by a scored `[[a_]]` (or scored `[[span_]]` before a
/// nested blockquote), live `Table.php` swallows the first line of the scored
/// inline construct (plus any joined continuation or nested `<blockquote>`
/// opener on that boundary).
pub(super) fn lower_wikidot_table_scored_inline_swallow<'t>(
    elements: &mut Vec<Element<'t>>,
    in_blockquote: bool,
) -> Vec<Element<'t>> {
    let mut hoisted_after_bq = Vec::new();
    let mut i = 0;
    while i < elements.len() {
        // #955/#956/#957 (rc328-16/17/18): Unscored `[[a]]` opening in a Paragraph
        // and closing inside an immediately following Blockquote that starts with
        // an inner scored `[[a_]]...[[/a]]` followed by a nested Blockquote or
        // continuation line.
        if i + 1 < elements.len()
            && let (Element::Container(first), Element::Container(second)) =
                (&elements[i], &elements[i + 1])
            && first.ctype() == ContainerType::Paragraph
            && second.ctype() == ContainerType::Blockquote
            && let Some((_, clean_attrs, target, false, _)) =
                inspect_trailing_open_anchor(first.elements())
            && lower_wikidot_unscored_outer_bq_inner_scored(
                &mut elements[i..=i + 1],
                &clean_attrs,
                target,
            )
        {
            i += 2;
            continue;
        }

        if let Element::Container(bq) = &mut elements[i]
            && bq.ctype() == ContainerType::Blockquote
        {
            let hoisted =
                lower_wikidot_table_scored_inline_swallow(bq.elements_mut(), true);
            if !hoisted.is_empty() {
                let inserted = hoisted.len();
                elements.splice(i + 1..i + 1, hoisted);
                i += 1 + inserted;
                continue;
            }
            i += 1;
            continue;
        }

        if matches!(
            &elements[i],
            Element::Table(table) if table.table_type == crate::tree::TableType::Simple
        ) && i + 1 < elements.len()
        {
            let start_idx = if matches!(elements[i + 1], Element::LineBreak)
                && i + 2 < elements.len()
            {
                i + 2
            } else {
                i + 1
            };
            // Top-level multiline scored `[[a_]]` already lowered to a bare
            // `Element::Anchor` directly after `Table(Simple)` (rc298-13).
            if !in_blockquote
                && let Element::Anchor {
                    elements: anchor_elems,
                    ..
                } = &mut elements[start_idx]
                && let Some(lb_idx) = anchor_elems
                    .iter()
                    .position(|e| matches!(e, Element::LineBreak))
                && lb_idx + 1 < anchor_elems.len()
            {
                let tail: Vec<_> = anchor_elems.drain(lb_idx + 1..).collect();
                elements.remove(start_idx);
                if start_idx == i + 2 {
                    elements.remove(i + 1);
                }
                let tail_len = tail.len();
                elements.splice(i + 1..i + 1, tail);
                i += 1 + tail_len;
                continue;
            }
            let is_scored_anchor = matches!(
                &elements[start_idx],
                Element::Partial(PartialElement::InlineAnchorOpen(attrs, _))
                    if attrs.get().contains_key(
                        crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE
                    )
            );
            let is_scored_span = matches!(
                &elements[start_idx],
                Element::Partial(PartialElement::InlineSpanOpen(attrs, _, _))
                    if attrs.get().contains_key("data-ftml-score-span")
            );
            if is_scored_anchor || is_scored_span {
                let close_idx = elements[start_idx + 1..].iter().enumerate().find_map(
                    |(off, elem)| {
                        if is_block_like_element(elem) {
                            return Some(None);
                        }
                        let is_close = if is_scored_anchor {
                            matches!(
                                elem,
                                Element::Partial(PartialElement::InlineAnchorClose(_))
                            )
                        } else {
                            matches!(
                                elem,
                                Element::Partial(PartialElement::InlineSpanClose(_))
                            )
                        };
                        if is_close {
                            Some(Some(start_idx + 1 + off))
                        } else {
                            None
                        }
                    },
                );
                if let Some(Some(close_idx)) = close_idx {
                    let first_lb = elements[start_idx + 1..close_idx]
                        .iter()
                        .position(|e| matches!(e, Element::LineBreak))
                        .map(|off| start_idx + 1 + off);
                    if is_scored_anchor
                        && let Some(lb_idx) = first_lb
                        && lb_idx + 1 < close_idx
                    {
                        // Multiline scored `[[a_]]` (rc298-10..13): swallow line 1
                        // and leave remaining lines bare outside `<a>`.
                        elements.remove(close_idx);
                        elements.drain(i + 1..=lb_idx);
                        i += 1;
                        continue;
                    }
                    if in_blockquote
                        && first_lb.is_none()
                        && close_idx + 1 < elements.len()
                    {
                        if let Element::Container(inner_bq) = &mut elements[close_idx + 1]
                            && inner_bq.ctype() == ContainerType::Blockquote
                        {
                            // Nested `>>` blockquote opener swallowed (rc298-01, 02, 16).
                            let inner_elems = std::mem::take(inner_bq.elements_mut());
                            elements.drain(i + 1..=close_idx);
                            elements.remove(i + 1);
                            let inner_len = inner_elems.len();
                            elements.splice(i + 1..i + 1, inner_elems);
                            let after_inner = i + 1 + inner_len;
                            if after_inner < elements.len() {
                                hoisted_after_bq.extend(elements.drain(after_inner..));
                            }
                            break;
                        }
                        if is_scored_anchor
                            && elements[close_idx + 1..]
                                .iter()
                                .all(|e| !is_block_like_element(e))
                        {
                            // Same-depth continuation or same-line tail swallowed
                            // (rc297-07, rc297-11, rc298-04).
                            elements.drain(i + 1..);
                            break;
                        }
                    }
                }
            }
        }
        i += 1;
    }
    hoisted_after_bq
}

/// #852 (`Div.php`): When a definition-list value opens an unscored `[[div]]`
/// (whose body starts with a `<p>`) or a multiline scored `[[div_]]`, live
/// Wikidot closes `</dl>` at the line/paragraph boundary and leaks the
/// remainder outside the definition list.
pub(super) fn lower_wikidot_deflist_div_breaks<'t>(elements: &mut Vec<Element<'t>>) {
    let mut i = 0;
    while i < elements.len() {
        let split = if let Element::DefinitionList(items) = &mut elements[i] {
            items.iter_mut().enumerate().find_map(|(idx, item)| {
                let [Element::Container(div)] = item.value_elements.as_mut_slice() else {
                    return None;
                };
                if div.ctype() != ContainerType::Div {
                    return None;
                }
                let is_scored = div
                    .attributes()
                    .get()
                    .contains_key(crate::tree::WIKIDOT_SCORED_DIV_MARKER);
                if !is_scored
                    && matches!(
                        div.elements().first(),
                        Some(Element::Container(p)) if p.ctype() == ContainerType::Paragraph
                    )
                {
                    let after = std::mem::take(div.elements_mut());
                    item.value_elements.clear();
                    Some((idx, false, after))
                } else if is_scored
                    && let Some(lb_pos) = div
                        .elements()
                        .iter()
                        .position(|e| matches!(e, Element::LineBreak))
                    && lb_pos > 0
                    && lb_pos + 1 < div.elements().len()
                {
                    let after = div.elements_mut().drain(lb_pos..).skip(1).collect();
                    Some((idx, true, after))
                } else {
                    None
                }
            })
            .map(|(idx, is_scored, mut after)| {
                let trailing_items = items.split_off(idx + 1);
                if !is_scored {
                    after.push(Element::LineBreak);
                }
                let has_trailing_items = !trailing_items.is_empty();
                if has_trailing_items {
                    after.push(Element::DefinitionList(trailing_items));
                }
                (after, is_scored, has_trailing_items)
            })
        } else {
            None
        };

        if let Some((mut after, is_scored, has_trailing_items)) = split {
            if !has_trailing_items
                && let Some(Element::Container(next_p)) = elements.get_mut(i + 1)
                && next_p.ctype() == ContainerType::Paragraph
            {
                let next_elements = std::mem::take(next_p.elements_mut());
                elements.remove(i + 1);
                if is_scored {
                    after.push(Element::LineBreak);
                }
                after.extend(next_elements);
            }
            let inserted = after.len();
            elements.splice(i + 1..i + 1, after);
            i += 1 + inserted;
            continue;
        }
        i += 1;
    }
}

pub(super) fn merge_wikidot_scored_anchor_html_paragraphs<'t>(
    elements: &mut Vec<Element<'t>>,
) {
    let mut i = 0;
    while i + 1 < elements.len() {
        let (head, tail) = elements.split_at_mut(i + 1);
        let merged = if let (
            Element::Container(first),
            Some(Element::Container(second)),
        ) = (&mut head[i], tail.first_mut())
            && first.ctype() == ContainerType::Paragraph
            && second.ctype() == ContainerType::Paragraph
            && matches!(
                first.elements().last(),
                Some(Element::Partial(crate::tree::PartialElement::InlineAnchorClose(_)))
            )
            && first.elements().iter().rev().skip(1).any(|elem| {
                matches!(
                    elem,
                    Element::Partial(crate::tree::PartialElement::InlineAnchorOpen(attrs, _))
                        if attrs.get().contains_key(
                            crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE
                        )
                )
            })
            && matches!(second.elements().first(), Some(Element::Html { .. }))
        {
            first
                .elements_mut()
                .extend(std::mem::take(second.elements_mut()));
            elements.remove(i + 1);
            true
        } else {
            false
        };
        if !merged {
            i += 1;
        }
    }
}

pub(super) fn clean_wikidot_anchor_attributes<'t>(
    attrs: &AttributeMap<'t>,
) -> AttributeMap<'t> {
    let mut clean = AttributeMap::new();
    for (key, value) in attrs.get() {
        if !key.starts_with("data-ftml-") {
            clean.insert(key.as_ref(), value.clone());
        }
    }
    clean
}

pub(super) fn is_wikidot_scored_anchor_attrs(attrs: &AttributeMap<'_>) -> bool {
    attrs
        .get()
        .contains_key(crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE)
        && !attrs.get().contains_key("data-ftml-literal-nested-anchor")
}

pub(super) fn is_wikidot_unscored_anchor_attrs(attrs: &AttributeMap<'_>) -> bool {
    !attrs
        .get()
        .contains_key(crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE)
        && !attrs.get().contains_key("data-ftml-literal-nested-anchor")
}

pub(super) fn is_anchor_open(elem: &Element<'_>) -> bool {
    matches!(elem, Element::Partial(PartialElement::InlineAnchorOpen(..)))
}

pub(super) fn is_anchor_close(elem: &Element<'_>) -> bool {
    matches!(elem, Element::Partial(PartialElement::InlineAnchorClose(_)))
}

pub(super) fn has_any_anchor_partial(elems: &[Element<'_>]) -> bool {
    elems
        .iter()
        .any(|e| is_anchor_open(e) || is_anchor_close(e))
}

/// Inspects a flat inline slice for zero or more balanced `[Open, ..., Close]`
/// pairs followed by a single trailing unclosed `Open` with non-empty content
/// after it. Returns `(open_idx, clean_attrs, target, scored, had_prior_pair)`.
pub(super) fn inspect_trailing_open_anchor<'t>(
    elems: &[Element<'t>],
) -> Option<(
    usize,
    AttributeMap<'t>,
    Option<crate::tree::AnchorTarget>,
    bool,
    bool,
)> {
    let mut open: Option<(usize, &AttributeMap<'t>, Option<crate::tree::AnchorTarget>)> =
        None;
    let mut prior_pairs = 0usize;
    for (idx, elem) in elems.iter().enumerate() {
        match elem {
            Element::Partial(PartialElement::InlineAnchorOpen(attrs, target)) => {
                if open.is_some() {
                    return None;
                }
                open = Some((idx, attrs, *target));
            }
            Element::Partial(PartialElement::InlineAnchorClose(_)) => {
                open.take()?;
                prior_pairs += 1;
            }
            _ => {}
        }
    }
    let (idx, attrs, target) = open?;
    if idx + 1 >= elems.len() {
        return None;
    }
    let scored = is_wikidot_scored_anchor_attrs(attrs);
    if !scored && !is_wikidot_unscored_anchor_attrs(attrs) {
        return None;
    }
    Some((
        idx,
        clean_wikidot_anchor_attributes(attrs),
        target,
        scored,
        prior_pairs > 0,
    ))
}

/// Lowers all balanced `[Open, ..., Close]` pairs and the final unclosed
/// `[Open, ...tail...]` in `elems` into concrete `Element::Anchor` nodes.
pub(super) fn lower_inline_anchors_with_trailing_open<'t>(elems: &mut Vec<Element<'t>>) {
    let mut out = Vec::with_capacity(elems.len());
    let mut iter = std::mem::take(elems).into_iter();
    while let Some(elem) = iter.next() {
        if let Element::Partial(PartialElement::InlineAnchorOpen(attrs, target)) = elem {
            let clean = clean_wikidot_anchor_attributes(&attrs);
            let mut body = Vec::new();
            for next in iter.by_ref() {
                if is_anchor_close(&next) {
                    break;
                }
                body.push(next);
            }
            out.push(Element::Anchor {
                elements: Box::new(body),
                attributes: clean,
                target,
            });
        } else {
            out.push(elem);
        }
    }
    *elems = out;
}

/// Checks whether a `Paragraph`'s elements end with `[..., InlineAnchorClose]`
/// (with non-empty content before the close and no other anchor partials).
pub(super) fn para_ends_with_single_anchor_close(elems: &[Element<'_>]) -> bool {
    elems.len() >= 2
        && is_anchor_close(elems.last().unwrap())
        && elems
            .split_last()
            .is_some_and(|(_, init)| !has_any_anchor_partial(init))
}

/// Checks whether a `Paragraph`'s elements contain a single `InlineAnchorClose`
/// immediately followed by `LineBreak` and non-empty continuation elements.
/// Returns the index of `InlineAnchorClose`.
pub(super) fn para_anchor_close_before_continuation(
    elems: &[Element<'_>],
) -> Option<usize> {
    let mut close_idx = None;
    for (idx, elem) in elems.iter().enumerate() {
        if is_anchor_open(elem) {
            return None;
        }
        if is_anchor_close(elem) {
            if close_idx.is_some() {
                return None;
            }
            close_idx = Some(idx);
        }
    }
    let idx = close_idx?;
    if idx > 0 && idx + 2 < elems.len() && matches!(elems[idx + 1], Element::LineBreak) {
        Some(idx)
    } else {
        None
    }
}

pub(super) fn empty_anchor<'t>(
    attrs: &AttributeMap<'t>,
    target: Option<crate::tree::AnchorTarget>,
) -> Element<'t> {
    Element::Anchor {
        elements: Box::new(Vec::new()),
        attributes: attrs.clone(),
        target,
    }
}

pub(super) fn is_block_like_element(elem: &Element<'_>) -> bool {
    matches!(
        elem,
        Element::Container(c)
            if matches!(
                c.ctype(),
                ContainerType::Paragraph
                    | ContainerType::Blockquote
                    | ContainerType::Div
                    | ContainerType::Header(_)
                    | ContainerType::Hidden
            )
    ) || matches!(
        elem,
        Element::List { .. }
            | Element::Table { .. }
            | Element::Code(_)
            | Element::Collapsible { .. }
            | Element::TabView(_)
    )
}

pub(super) fn elements_contain_anchor(elems: &[Element<'_>]) -> bool {
    for elem in elems {
        match elem {
            Element::Anchor { .. }
            | Element::Partial(PartialElement::InlineAnchorOpen(..)) => return true,
            Element::Container(c) if elements_contain_anchor(c.elements()) => {
                return true;
            }
            Element::Table(t)
                if t.rows.iter().any(|r| {
                    r.cells.iter().any(|c| elements_contain_anchor(&c.elements))
                }) =>
            {
                return true;
            }
            Element::TabView(items)
                if items
                    .iter()
                    .any(|it| elements_contain_anchor(it.elements())) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// REFCORR330 (#962/#963/#964):
/// - Unwrap `<p>[[a]]...<br /></p>` between `[[table]]` (inside an unclosed
///   unscored outer `[[a]]`) and `<dl>` (`refcorr330-12/13/14`).
/// - Close an unclosed outer scored `[[a_]]` before `[[table]]`/`[[tabview]]`
///   containing an inner anchor and drop the unmatched outer `[[/a]]` after a
///   trailing paragraph (`refcorr330-07/10`).
/// - Strip the single `<br />` between an inner anchor closer and literal
///   `[[/tab]]` inside a dissolved scored-anchor `[[tabview]]` (`refcorr330-08/09`).
pub(super) fn elems_concat_contains(elems: &[Element<'_>], needle: &str) -> bool {
    let mut buf = String::new();
    for e in elems {
        if let Element::Text(t) = e {
            buf.push_str(t);
            if buf.contains(needle) {
                return true;
            }
        } else {
            buf.clear();
        }
    }
    false
}

pub(super) fn elems_text_starts_with(elems: &[Element<'_>], needle: &str) -> bool {
    let mut buf = String::new();
    for e in elems {
        if let Element::Text(t) = e {
            buf.push_str(t);
            if buf.len() >= needle.len() {
                return buf.starts_with(needle);
            }
        } else {
            break;
        }
    }
    buf.starts_with(needle)
}

pub(super) fn lower_wikidot_anchor_table_and_tail_fixes<'t>(
    elements: &mut Vec<Element<'t>>,
) {
    // 1. Strip `<br />` between inner anchor closer and literal `[[/tab]]` (refcorr330-08/09).
    for elem in elements.iter_mut() {
        if let Element::Container(c) = elem
            && c.ctype() == ContainerType::Paragraph
            && starts_with_wikidot_scored_anchor(c.elements())
            && elems_concat_contains(c.elements(), "[[tabview]]")
        {
            let p_elems = c.elements_mut();
            let mut j = 0;
            while j + 2 < p_elems.len() {
                let is_inner_close = matches!(
                    p_elems[j],
                    Element::Partial(PartialElement::InlineAnchorClose(_))
                        | Element::Anchor { .. }
                );
                if is_inner_close
                    && matches!(p_elems[j + 1], Element::LineBreak)
                    && elems_text_starts_with(&p_elems[j + 2..], "[[/tab]]")
                {
                    p_elems.remove(j + 1);
                } else {
                    j += 1;
                }
            }
        }
    }

    // 2. Lower bare `InlineAnchorOpen(inner) ... LineBreak` between `Table(Advanced)`
    // (preceded by unclosed unscored outer `[[a]]`) and `DefinitionList` into concrete
    // bare `Element::Anchor`s so `inline_scope` does not wrap them in `<p>` (refcorr330-12/13/14).
    let mut i = 1;
    while i + 2 < elements.len() {
        let outer_open: Option<(
            AttributeMap<'t>,
            Option<crate::tree::AnchorTarget>,
            bool,
        )> = match &elements[i - 1] {
            Element::Container(p)
                if p.ctype() == ContainerType::Paragraph && p.elements().len() == 1 =>
            {
                if let Element::Partial(PartialElement::InlineAnchorOpen(attrs, target)) =
                    &p.elements()[0]
                    && is_wikidot_unscored_anchor_attrs(attrs)
                {
                    Some((clean_wikidot_anchor_attributes(attrs), *target, true))
                } else {
                    None
                }
            }
            Element::Partial(PartialElement::InlineAnchorOpen(attrs, target))
                if is_wikidot_unscored_anchor_attrs(attrs) =>
            {
                Some((clean_wikidot_anchor_attributes(attrs), *target, false))
            }
            _ => None,
        };
        let is_adv_table = matches!(
            &elements[i],
            Element::Table(t) if t.table_type == crate::tree::TableType::Advanced
        );
        if let Some((outer_attrs, outer_target, outer_in_para)) = outer_open
            && is_adv_table
            && let Element::Partial(PartialElement::InlineAnchorOpen(
                inner_attrs,
                inner_target,
            )) = &elements[i + 1]
            && is_wikidot_unscored_anchor_attrs(inner_attrs)
        {
            let inner_clean = clean_wikidot_anchor_attributes(inner_attrs);
            let inner_t = *inner_target;
            let mut dl_idx = i + 2;
            while dl_idx < elements.len()
                && !is_block_like_element(&elements[dl_idx])
                && !matches!(elements[dl_idx], Element::DefinitionList(_))
                && !is_anchor_open(&elements[dl_idx])
                && !is_anchor_close(&elements[dl_idx])
            {
                dl_idx += 1;
            }
            if dl_idx > i + 2
                && dl_idx < elements.len()
                && matches!(elements[dl_idx], Element::DefinitionList(_))
                && matches!(elements[dl_idx - 1], Element::LineBreak)
            {
                if outer_in_para && let Element::Container(p_mut) = &mut elements[i - 1] {
                    p_mut.elements_mut()[0] = empty_anchor(&outer_attrs, outer_target);
                } else if !outer_in_para {
                    elements[i - 1] = empty_anchor(&outer_attrs, outer_target);
                }
                let mut inner_elems: Vec<_> = elements.drain(i + 1..dl_idx).collect();
                inner_elems.remove(0); // remove inner InlineAnchorOpen
                let lowered = vec![
                    empty_anchor(&outer_attrs, outer_target),
                    Element::Anchor {
                        elements: Box::new(inner_elems),
                        attributes: inner_clean,
                        target: inner_t,
                    },
                ];
                elements.splice(i + 1..i + 1, lowered);
                // Drop up to 2 unmatched `InlineAnchorClose`s after the DefinitionList
                // (one for the inner `[[/a]]` and one for the outer `[[/a]]`).
                let mut dropped = 0usize;
                let mut scan = i + 4; // after empty_anchor, inner_anchor, DefinitionList
                while scan < elements.len() && dropped < 2 {
                    if is_anchor_close(&elements[scan]) {
                        elements.remove(scan);
                        dropped += 1;
                        continue;
                    }
                    if is_anchor_open(&elements[scan]) {
                        break;
                    }
                    if let Element::Container(c) = &mut elements[scan]
                        && c.ctype() == ContainerType::Paragraph
                    {
                        let pe = c.elements_mut();
                        let mut k = 0;
                        while k < pe.len() && dropped < 2 {
                            if is_anchor_open(&pe[k]) {
                                break;
                            }
                            if is_anchor_close(&pe[k]) {
                                pe.remove(k);
                                dropped += 1;
                            } else {
                                k += 1;
                            }
                        }
                        if pe.is_empty() {
                            elements.remove(scan);
                            continue;
                        }
                    }
                    scan += 1;
                }
                i += 3;
                continue;
            }
        }
        i += 1;
    }

    // 3. Unclosed outer scored `[[a_]]` followed by non-paragraph block(s) where a
    // Table(Advanced) or TabView contains an inner anchor, followed by a tail ending
    // in `InlineAnchorClose` (refcorr330-07/10).
    let mut i = 0;
    while i < elements.len() {
        let open_info: Option<(
            AttributeMap<'t>,
            Option<crate::tree::AnchorTarget>,
            bool,
        )> = match &elements[i] {
            Element::Partial(PartialElement::InlineAnchorOpen(attrs, target))
                if is_wikidot_scored_anchor_attrs(attrs) =>
            {
                Some((clean_wikidot_anchor_attributes(attrs), *target, false))
            }
            Element::Container(p)
                if p.ctype() == ContainerType::Paragraph && p.elements().len() == 1 =>
            {
                if let Element::Partial(PartialElement::InlineAnchorOpen(attrs, target)) =
                    &p.elements()[0]
                    && is_wikidot_scored_anchor_attrs(attrs)
                {
                    Some((clean_wikidot_anchor_attributes(attrs), *target, true))
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some((clean_attrs, target, in_para)) = open_info {
            let mut j = i + 1;
            let mut saw_inner_anchor_block = false;
            while j < elements.len()
                && ((is_block_like_element(&elements[j])
                    && !matches!(
                        &elements[j],
                        Element::Container(c) if c.ctype() == ContainerType::Paragraph
                    ))
                    || matches!(elements[j], Element::LineBreak | Element::LineBreaks(_))
                    || matches!(
                        &elements[j],
                        Element::Text(t) if t.chars().all(|c| matches!(c, '\n' | ' ' | '\t'))
                    ))
            {
                let is_anchor_holder = matches!(
                    &elements[j],
                    Element::Table(t) if t.table_type == crate::tree::TableType::Advanced
                ) || matches!(&elements[j], Element::TabView(_));
                if is_anchor_holder
                    && elements_contain_anchor(std::slice::from_ref(&elements[j]))
                {
                    saw_inner_anchor_block = true;
                }
                j += 1;
            }
            if saw_inner_anchor_block && j < elements.len() {
                let (head, tail) = elements.split_at_mut(j);
                if let Some(Element::Container(tail_mut)) = tail.first_mut()
                    && tail_mut.ctype() == ContainerType::Paragraph
                    && para_ends_with_single_anchor_close(tail_mut.elements())
                {
                    let anchor = match (&mut head[i], in_para) {
                        (Element::Container(p), true) => &mut p.elements_mut()[0],
                        (element, _) => element,
                    };
                    *anchor = empty_anchor(&clean_attrs, target);
                    tail_mut.elements_mut().pop();
                    i = j + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
}

pub(super) fn lower_wikidot_unscored_outer_bq_inner_scored<'t>(
    pair: &mut [Element<'t>],
    outer_attrs: &AttributeMap<'t>,
    outer_target: Option<crate::tree::AnchorTarget>,
) -> bool {
    let Some((first, second)) = pair.split_first_mut() else {
        return false;
    };
    let Some(Element::Container(second_mut)) = second.first_mut() else {
        return false;
    };
    let case_a_lowered = {
        let bq_elems = second_mut.elements();
        let mut lowered = false;

        // Case A (rc328-16 / rc328-17):
        // `[..., inner scored anchor, Blockquote([Paragraph([..., InlineAnchorClose])])]`
        if let [lead_slice @ .., Element::Container(child_bq)] = bq_elems
            && !lead_slice.is_empty()
            && child_bq.ctype() == ContainerType::Blockquote
            && child_bq.elements().len() == 1
            && let Some(Element::Container(child_p)) = child_bq.elements().first()
            && child_p.ctype() == ContainerType::Paragraph
            && para_ends_with_single_anchor_close(child_p.elements())
        {
            let scored_inner_range: Option<(
                bool,
                usize,
                AttributeMap<'t>,
                Option<crate::tree::AnchorTarget>,
            )> = if lead_slice.len() == 1
                && let Element::Container(lp) = &lead_slice[0]
                && lp.ctype() == ContainerType::Paragraph
                && let Some(c_idx) = find_wikidot_scored_anchor_close(lp.elements(), 0)
                && c_idx + 1 == lp.elements().len()
                && let Some(Element::Partial(PartialElement::InlineAnchorOpen(
                    attrs,
                    target,
                ))) = lp.elements().first()
            {
                Some((true, c_idx, clean_wikidot_anchor_attributes(attrs), *target))
            } else if let Some(c_idx) = find_wikidot_scored_anchor_close(lead_slice, 0)
                && c_idx + 1 == lead_slice.len()
                && let Some(Element::Partial(PartialElement::InlineAnchorOpen(
                    attrs,
                    target,
                ))) = lead_slice.first()
            {
                Some((
                    false,
                    c_idx,
                    clean_wikidot_anchor_attributes(attrs),
                    *target,
                ))
            } else {
                None
            };
            if let Some((in_para, _, inner_attrs, inner_target)) = scored_inner_range
                && let Some(Element::Container(mut child_bq)) =
                    second_mut.elements_mut().pop()
                && let Some(Element::Container(mut child_p)) =
                    child_bq.elements_mut().pop()
            {
                if let Element::Container(first_mut) = first {
                    lower_inline_anchors_with_trailing_open(first_mut.elements_mut());
                }
                let mut lead_elems = std::mem::take(second_mut.elements_mut());
                let mut paragraph_elements = None;
                if in_para && let Some(Element::Container(p)) = lead_elems.first_mut() {
                    paragraph_elements = Some(std::mem::take(p.elements_mut()));
                }
                if let Some(elements) = paragraph_elements {
                    lead_elems = elements;
                }
                lead_elems.remove(0);
                lead_elems.pop(); // remove inner InlineAnchorClose
                let inner_anchor = Element::Anchor {
                    elements: Box::new(lead_elems),
                    attributes: inner_attrs,
                    target: inner_target,
                };
                let mut inner_p = std::mem::take(child_p.elements_mut());
                inner_p.pop(); // remove outer InlineAnchorClose
                *child_bq.elements_mut() = inner_p;
                *second_mut.elements_mut() = vec![
                    empty_anchor(outer_attrs, outer_target),
                    empty_anchor(outer_attrs, outer_target),
                    inner_anchor,
                    Element::Container(child_bq),
                ];
                lowered = true;
            }
        }
        lowered
    };
    if case_a_lowered {
        return true;
    }

    // Case B (rc328-18):
    // `[Paragraph([scored_open, ..., scored_close, LineBreak?, cont..., outer_close])]`
    // or bare `[scored_open, ..., scored_close, LineBreak?, cont..., outer_close]`
    let bq_elems = second_mut.elements();
    let (in_para, close_idx, total_len, inner_attrs, inner_target) = if bq_elems.len()
        == 1
        && let Element::Container(p) = &bq_elems[0]
        && p.ctype() == ContainerType::Paragraph
        && let Some(c_idx) = find_wikidot_scored_anchor_close(p.elements(), 0)
        && c_idx + 2 <= p.elements().len()
        && is_anchor_close(p.elements().last().unwrap())
        && !p
            .elements()
            .get(c_idx + 1..p.elements().len().saturating_sub(1))
            .unwrap_or(&[])
            .iter()
            .any(|e| is_anchor_open(e) || is_anchor_close(e))
        && let Some(Element::Partial(PartialElement::InlineAnchorOpen(attrs, target))) =
            p.elements().first()
    {
        (
            true,
            c_idx,
            p.elements().len(),
            clean_wikidot_anchor_attributes(attrs),
            *target,
        )
    } else if let Some(c_idx) = find_wikidot_scored_anchor_close(bq_elems, 0)
        && c_idx + 2 <= bq_elems.len()
        && is_anchor_close(bq_elems.last().unwrap())
        && !bq_elems
            .get(c_idx + 1..bq_elems.len().saturating_sub(1))
            .unwrap_or(&[])
            .iter()
            .any(|e| is_anchor_open(e) || is_anchor_close(e))
        && let Some(Element::Partial(PartialElement::InlineAnchorOpen(attrs, target))) =
            bq_elems.first()
    {
        (
            false,
            c_idx,
            bq_elems.len(),
            clean_wikidot_anchor_attributes(attrs),
            *target,
        )
    } else {
        return false;
    };

    if total_len <= close_idx + 2 {
        return false;
    }

    if let Element::Container(first_mut) = first {
        lower_inline_anchors_with_trailing_open(first_mut.elements_mut());
    }
    let mut all = std::mem::take(second_mut.elements_mut());
    let mut paragraph_elements = None;
    if in_para && let Some(Element::Container(paragraph)) = all.first_mut() {
        paragraph_elements = Some(std::mem::take(paragraph.elements_mut()));
    }
    if let Some(elements) = paragraph_elements {
        all = elements;
    }
    let mut rest = all.split_off(close_idx + 1);
    rest.pop(); // remove outer InlineAnchorClose
    while matches!(rest.first(), Some(Element::LineBreak)) {
        rest.remove(0);
    }
    all.remove(0);
    all.pop(); // remove inner InlineAnchorClose
    let inner_anchor = Element::Anchor {
        elements: Box::new(all),
        attributes: inner_attrs,
        target: inner_target,
    };
    let mut new_bq = vec![
        empty_anchor(outer_attrs, outer_target),
        empty_anchor(outer_attrs, outer_target),
        inner_anchor,
        Element::LineBreak,
    ];
    new_bq.extend(rest);
    *second_mut.elements_mut() = new_bq;
    true
}

pub(super) fn lower_wikidot_cross_blockquote_anchors<'t>(
    elements: &mut Vec<Element<'t>>,
) {
    let mut i = 0;
    while i < elements.len() {
        // #844 / rc286-12: Bare scored `[[a_]]` inline run before a single-paragraph
        // Blockquote whose paragraph has `Close, LineBreak, continuation`.
        if !is_block_like_element(&elements[i]) {
            let mut bq_idx = i;
            while bq_idx < elements.len() && !is_block_like_element(&elements[bq_idx]) {
                bq_idx += 1;
            }
            if bq_idx < elements.len() {
                let (head, tail) = elements.split_at_mut(bq_idx);
                if let Some(Element::Container(bq_mut)) = tail.first_mut()
                    && bq_mut.ctype() == ContainerType::Blockquote
                    && bq_mut.elements().len() == 1
                    && let Some(Element::Container(bq_para_mut)) =
                        bq_mut.elements_mut().first_mut()
                    && bq_para_mut.ctype() == ContainerType::Paragraph
                    && let Some(close_idx) =
                        para_anchor_close_before_continuation(bq_para_mut.elements())
                    && let Some((_, clean_attrs, target, true, false)) =
                        inspect_trailing_open_anchor(&head[i..])
                {
                    bq_para_mut.elements_mut().drain(close_idx..close_idx + 2);
                    bq_mut
                        .elements_mut()
                        .insert(0, empty_anchor(&clean_attrs, target));
                    let mut lead: Vec<_> = elements.drain(i..bq_idx).collect();
                    lower_inline_anchors_with_trailing_open(&mut lead);
                    elements.insert(
                        i,
                        Element::Container(Box::new(Container::new(
                            ContainerType::Paragraph,
                            lead,
                            AttributeMap::new(),
                        ))),
                    );
                    i += 2;
                    continue;
                }
            }
        }

        // #844: Scored `[[a_]]` opening in a Paragraph with content and closing
        // inside an immediately following single-paragraph Blockquote.
        if i + 1 < elements.len() {
            let (head, tail) = elements.split_at_mut(i + 1);
            if let (Element::Container(first_mut), Some(Element::Container(second_mut))) =
                (&mut head[i], tail.first_mut())
                && first_mut.ctype() == ContainerType::Paragraph
                && second_mut.ctype() == ContainerType::Blockquote
                && second_mut.elements().len() == 1
                && let Some(Element::Container(child_para)) =
                    second_mut.elements_mut().first_mut()
                && child_para.ctype() == ContainerType::Paragraph
                && para_ends_with_single_anchor_close(child_para.elements())
                && let Some((_, clean_attrs, target, true, false)) =
                    inspect_trailing_open_anchor(first_mut.elements())
            {
                lower_inline_anchors_with_trailing_open(first_mut.elements_mut());
                let mut inner = std::mem::take(child_para.elements_mut());
                second_mut.elements_mut().remove(0);
                inner.pop();
                second_mut.elements_mut().push(Element::Anchor {
                    elements: Box::new(inner),
                    attributes: clean_attrs,
                    target,
                });
                i += 2;
                continue;
            }
        }

        if let Element::Container(bq) = &mut elements[i]
            && bq.ctype() == ContainerType::Blockquote
        {
            let lowered_depth_drop_cont =
                lower_wikidot_blockquote_anchor_tree(bq.elements_mut());
            if lowered_depth_drop_cont
                && i + 1 < elements.len()
                && !is_block_like_element(&elements[i + 1])
            {
                // #820 (rc288-04): trailing bare inline text after a lowered
                // depth-drop scored-anchor blockquote wraps in `<p>`.
                let mut end = i + 1;
                while end < elements.len() && !is_block_like_element(&elements[end]) {
                    end += 1;
                }
                let tail: Vec<_> = elements.drain(i + 1..end).collect();
                elements.insert(
                    i + 1,
                    Element::Container(Box::new(Container::new(
                        ContainerType::Paragraph,
                        tail,
                        AttributeMap::new(),
                    ))),
                );
            }
        }
        i += 1;
    }
}

/// Finds a single-branch leading `Blockquote` chain ending in a `Blockquote`
/// whose elements have a single trailing unclosed scored `InlineAnchorOpen`
/// (no prior pairs, no child blockquotes). Intermediate blockquotes may have
/// either `[child_bq]` or `[child_bq, Paragraph(no anchor partials)]`.
pub(super) fn inspect_scored_depth_drop_chain<'t>(
    bq_elems: &[Element<'t>],
) -> Option<(usize, AttributeMap<'t>, Option<crate::tree::AnchorTarget>)> {
    if let Some((_, attrs, target, true, false)) = inspect_trailing_open_anchor(bq_elems)
        && !bq_elems.iter().any(|e| {
            matches!(e, Element::Container(c) if c.ctype() == ContainerType::Blockquote)
        })
    {
        return Some((0, attrs, target));
    }
    let child = match bq_elems {
        [Element::Container(child)] if child.ctype() == ContainerType::Blockquote => {
            child
        }
        [Element::Container(child), Element::Container(para)]
            if child.ctype() == ContainerType::Blockquote
                && para.ctype() == ContainerType::Paragraph
                && !has_any_anchor_partial(para.elements()) =>
        {
            child
        }
        _ => return None,
    };
    let (depth, attrs, target) = inspect_scored_depth_drop_chain(child.elements())?;
    Some((depth + 1, attrs, target))
}

pub(super) fn lower_scored_depth_drop_chain<'t>(
    bq_elems: &mut Vec<Element<'t>>,
    depth: usize,
    attrs: &AttributeMap<'t>,
    target: Option<crate::tree::AnchorTarget>,
) {
    if depth == 0 {
        lower_inline_anchors_with_trailing_open(bq_elems);
        return;
    }
    if let Element::Container(child) = &mut bq_elems[0] {
        lower_scored_depth_drop_chain(child.elements_mut(), depth - 1, attrs, target);
    }
    if depth == 1 {
        bq_elems.insert(1, empty_anchor(attrs, target));
    }
}

fn first_wikidot_blockquote_mut<'a, 't>(
    elements: &'a mut [Element<'t>],
) -> Option<(&'a mut [Element<'t>], &'a mut Container<'t>)> {
    for idx in 0..elements.len() {
        let (lead, tail) = elements.split_at_mut(idx);
        if let Some(Element::Container(blockquote)) = tail.first_mut()
            && blockquote.ctype() == ContainerType::Blockquote
        {
            return Some((lead, blockquote));
        }
    }
    None
}

/// Lowers cross-depth anchor crossings inside a `Blockquote`'s children.
/// Returns `true` if a depth-drop scored-anchor continuation (#820/#843/#845)
/// was lowered at this blockquote level.
pub(super) fn lower_wikidot_blockquote_anchor_tree<'t>(
    elems: &mut Vec<Element<'t>>,
) -> bool {
    // 1. Multi-step bounce (#843, rc293-01):
    //    `[Blockquote([Blockquote([Open(scored), d3])]), Paragraph(d1), Blockquote([Paragraph(d2, Close, LB, tail)])]`
    if let [
        Element::Container(first_bq),
        Element::Container(mid_para),
        Element::Container(last_bq),
    ] = elems.as_mut_slice()
        && first_bq.ctype() == ContainerType::Blockquote
        && first_bq.elements().len() == 1
        && mid_para.ctype() == ContainerType::Paragraph
        && !has_any_anchor_partial(mid_para.elements())
        && last_bq.ctype() == ContainerType::Blockquote
        && last_bq.elements().len() == 1
        && let Some(Element::Container(last_para)) = last_bq.elements_mut().first_mut()
        && last_para.ctype() == ContainerType::Paragraph
        && let Some(close_idx) =
            para_anchor_close_before_continuation(last_para.elements())
        && let Some((chain_depth, attrs, target)) =
            inspect_scored_depth_drop_chain(first_bq.elements())
        && chain_depth >= 1
    {
        lower_scored_depth_drop_chain(
            first_bq.elements_mut(),
            chain_depth,
            &attrs,
            target,
        );
        let inner = std::mem::take(mid_para.elements_mut());
        mid_para.elements_mut().push(Element::Anchor {
            elements: Box::new(inner),
            attributes: attrs.clone(),
            target,
        });
        last_para.elements_mut().drain(close_idx..close_idx + 2);
        last_bq
            .elements_mut()
            .insert(0, empty_anchor(&attrs, target));
        return true;
    }

    // 2. Depth-drop scored anchor with continuation (#820/#843/#845:
    //    rc288-01, rc288-02, rc288-04, rc293-02, rc293-08, rc293-09):
    //    `[Blockquote(chain...), Paragraph(d1, Close, LB, tail)]`
    if let [Element::Container(first_bq), Element::Container(close_para)] =
        elems.as_mut_slice()
        && first_bq.ctype() == ContainerType::Blockquote
        && close_para.ctype() == ContainerType::Paragraph
        && let Some(close_idx) =
            para_anchor_close_before_continuation(close_para.elements())
        && let Some((chain_depth, attrs, target)) =
            inspect_scored_depth_drop_chain(first_bq.elements())
    {
        lower_scored_depth_drop_chain(
            first_bq.elements_mut(),
            chain_depth,
            &attrs,
            target,
        );
        close_para.elements_mut().drain(close_idx..close_idx + 2);
        if chain_depth == 0 {
            elems.insert(1, empty_anchor(&attrs, target));
        }
        return true;
    }

    // 3. Unscored `[[a]]` with trailing ` _` before depth-drop + continuation (#845, rc293-10):
    //    `[Blockquote([Paragraph([Open(unscored), ..., LineBreak])]), Paragraph(d1, Close, LB, tail)]`
    if let [Element::Container(first_bq), Element::Container(close_para)] =
        elems.as_mut_slice()
        && first_bq.ctype() == ContainerType::Blockquote
        && first_bq.elements().len() == 1
        && let Some(Element::Container(inner_para)) = first_bq.elements_mut().first_mut()
        && inner_para.ctype() == ContainerType::Paragraph
        && matches!(inner_para.elements().last(), Some(Element::LineBreak))
        && let Some((_, attrs, target, false, false)) =
            inspect_trailing_open_anchor(inner_para.elements())
        && close_para.ctype() == ContainerType::Paragraph
        && let Some(close_idx) =
            para_anchor_close_before_continuation(close_para.elements())
    {
        lower_inline_anchors_with_trailing_open(inner_para.elements_mut());
        first_bq.elements_mut().push(empty_anchor(&attrs, target));
        let p_elems = close_para.elements_mut();
        let before: Vec<_> = p_elems.drain(..close_idx).collect();
        p_elems.remove(0); // remove InlineAnchorClose, keep LineBreak + tail
        p_elems.insert(
            0,
            Element::Anchor {
                elements: Box::new(before),
                attributes: attrs,
                target,
            },
        );
        return false;
    }

    // 4. Scored step-up with continuation (#820, rc288-03) or second scored anchor
    //    step-up without continuation (#821, rc288-06, rc288-07):
    //    `[...inline..., Blockquote([Paragraph(..., Close, ...)]), ...optional trailing...]`
    if let Some((lead, child_bq)) = first_wikidot_blockquote_mut(elems)
        && !lead.is_empty()
        && let Some((_, _attrs, _target, true, had_prior_pair)) =
            inspect_trailing_open_anchor(lead)
        && child_bq.elements().len() == 1
        && let Some(Element::Container(child_para)) = child_bq.elements_mut().first_mut()
        && child_para.ctype() == ContainerType::Paragraph
    {
        let bq_idx = lead.len();
        if let Some(close_idx) =
            para_anchor_close_before_continuation(child_para.elements())
        {
            child_para.elements_mut().drain(close_idx..close_idx + 2);
            let mut lead = elems.drain(..bq_idx).collect::<Vec<_>>();
            lower_inline_anchors_with_trailing_open(&mut lead);
            elems.splice(0..0, lead);
            return false;
        }
        if had_prior_pair && para_ends_with_single_anchor_close(child_para.elements()) {
            // #821 (rc288-06, rc288-07): second scored anchor on line crossing into
            // nested blockquote unwraps `<p>x3</p>` -> `x3`.
            let mut inner = std::mem::take(child_para.elements_mut());
            child_bq.elements_mut().remove(0);
            inner.pop();
            *child_bq.elements_mut() = inner;
            let mut lead: Vec<_> = elems.drain(..bq_idx).collect();
            lower_inline_anchors_with_trailing_open(&mut lead);
            elems.splice(0..0, lead);
            return false;
        }
    }

    // 5. Second scored anchor depth-drop without continuation (#821, rc288-08):
    //    `[Blockquote([...paired..., Open(scored), x2]), Paragraph([x3, Close])]`
    if let [Element::Container(first_bq), Element::Container(close_para)] =
        elems.as_mut_slice()
        && first_bq.ctype() == ContainerType::Blockquote
        && close_para.ctype() == ContainerType::Paragraph
        && para_ends_with_single_anchor_close(close_para.elements())
        && let Some((_, attrs, target, true, true)) =
            inspect_trailing_open_anchor(first_bq.elements())
    {
        lower_inline_anchors_with_trailing_open(first_bq.elements_mut());
        let mut inner = std::mem::take(close_para.elements_mut());
        elems.pop();
        inner.pop(); // remove InlineAnchorClose
        elems.push(Element::Anchor {
            elements: Box::new(inner),
            attributes: attrs,
            target,
        });
        return false;
    }

    // 6. Unscored lead + scored second anchor step-up without continuation (#821, rc288-09):
    //    `[Paragraph([...paired..., Open(scored), x2]), Blockquote([Paragraph([x3, Close])])]`
    if let [Element::Container(first_para), Element::Container(child_bq)] =
        elems.as_mut_slice()
        && first_para.ctype() == ContainerType::Paragraph
        && child_bq.ctype() == ContainerType::Blockquote
        && child_bq.elements().len() == 1
        && let Some(Element::Container(child_para)) = child_bq.elements_mut().first_mut()
        && child_para.ctype() == ContainerType::Paragraph
        && para_ends_with_single_anchor_close(child_para.elements())
        && let Some((_, attrs, target, true, true)) =
            inspect_trailing_open_anchor(first_para.elements())
    {
        lower_inline_anchors_with_trailing_open(first_para.elements_mut());
        let mut inner = std::mem::take(child_para.elements_mut());
        child_bq.elements_mut().remove(0);
        inner.pop(); // remove InlineAnchorClose
        child_bq.elements_mut().push(Element::Anchor {
            elements: Box::new(inner),
            attributes: attrs,
            target,
        });
        return false;
    }

    // Recurse into nested Blockquotes (e.g. rc288-02, rc293-09: `>>>` -> `>>`).
    let mut any_depth_drop_cont = false;
    for elem in elems.iter_mut() {
        if let Element::Container(child) = elem
            && child.ctype() == ContainerType::Blockquote
        {
            any_depth_drop_cont |=
                lower_wikidot_blockquote_anchor_tree(child.elements_mut());
        }
    }
    any_depth_drop_cont
}

/// Live's blockquote rule reassembles quoted lines for the later rules, so a
/// closed numbered list on the last quoted line can absorb the blockquote's
/// own close token when a scored alias close ate the newline in front of it.
/// libtidy then repairs the crossing and leaves a stray unclosed `<ul>`
/// opener after the quote. Marks that last blockquote so the Wikidot renderer
/// emits those bytes (nothing when footnotes append a footer after the body).
pub(crate) fn mark_wikidot_quote_list_repairs(
    elements: &mut [Element<'_>],
    has_trailing_footer: bool,
) {
    if has_trailing_footer {
        return;
    }
    let Some(last) = elements.last_mut() else {
        return;
    };
    if wikidot_crossed_numbered_quote(last)
        && let Element::Container(container) = last
    {
        container
            .attributes_mut()
            .insert(WIKIDOT_QUOTE_LIST_REPAIR_MARKER, cow!(""));
    }
}

pub(super) fn wikidot_crossed_numbered_quote(element: &Element<'_>) -> bool {
    let Element::Container(container) = element else {
        return false;
    };
    wikidot_crossed_numbered_container(container)
}

fn wikidot_crossed_numbered_container(container: &Container<'_>) -> bool {
    if container.ctype() != ContainerType::Blockquote {
        return false;
    }
    match container.elements().last() {
        Some(Element::List {
            ltype: ListType::Numbered,
            items,
            ..
        }) => items.last().is_some_and(|item| match item {
            ListItem::Elements { elements, .. } => {
                ParagraphStack::wikidot_run_ends_with_scored_alias(elements)
            }
            ListItem::SubList { .. } => false,
        }),
        Some(Element::Container(inner_container))
            if inner_container.ctype() == ContainerType::Blockquote =>
        {
            wikidot_crossed_numbered_container(inner_container)
        }
        _ => false,
    }
}

/// Live Wikidot's span and anchor rules delete the whitespace run in front of
/// a scored `[[span_]]` or `[[a_]]` opener from that run's first newline on,
/// so the newline does not separate the previous line from the opener's
/// chunk. Spaces before that first newline stay. Returns the number of run
/// tokens to skip when a paired scored alias opener follows; an unpaired
/// opener is literal text and keeps its break.
pub(super) fn wikidot_scored_alias_open_joins_previous_line<'r, 't>(
    parser: &Parser<'r, 't>,
) -> Option<usize> {
    if !parser.settings().layout.legacy() {
        return None;
    }
    debug_assert!(matches!(
        parser.current().token,
        Token::LineBreak | Token::ParagraphBreak
    ));
    wikidot_scored_alias_open_in_run(parser, true)
}

pub(crate) fn wikidot_scored_alias_open_after_break<'r, 't>(
    parser: &Parser<'r, 't>,
) -> bool {
    parser.settings().layout.legacy()
        && matches!(
            parser.look_ahead(0).map(|token| token.token),
            Some(Token::LineBreak | Token::ParagraphBreak)
        )
        && wikidot_scored_alias_open_in_run(parser, false).is_some()
}

pub(crate) fn wikidot_scored_alias_open_here<'r, 't>(parser: &Parser<'r, 't>) -> bool {
    if !parser.settings().layout.legacy() || parser.current().token != Token::LeftBlock {
        return false;
    }
    let source = parser.full_text().inner();
    let Some(head) = source.get(parser.current().span_end()..) else {
        return false;
    };
    let name_end = head
        .find(|character: char| character.is_whitespace() || character == ']')
        .unwrap_or(head.len());
    let Some(base) = head[..name_end].strip_suffix('_') else {
        return false;
    };
    if !(base.eq_ignore_ascii_case("span") || base.eq_ignore_ascii_case("a")) {
        return false;
    }
    let mut probe = parser.clone();
    crate::parsing::rule::impls::RULE_BLOCK
        .try_consume(&mut probe)
        .is_ok()
}

/// Scans one whitespace/break run for a scored alias opener. The run starts
/// at the parser's current token (`start_at_current`, used when that token is
/// the first newline) or at the next token (used when the current token is
/// the whitespace before the break). The opener only eats the run when its
/// rule really pairs, so the block rule is replayed on a probe parser
/// positioned at the opener.
pub(super) fn wikidot_scored_alias_open_in_run<'r, 't>(
    parser: &Parser<'r, 't>,
    start_at_current: bool,
) -> Option<usize> {
    let source = parser.full_text().inner();
    let mut steps = 0usize;
    let mut saw_break = false;
    let mut index = 0usize;
    loop {
        let (token, remaining_index) = if start_at_current && index == 0 {
            (parser.current(), 0)
        } else {
            let remaining_index = if start_at_current { index - 1 } else { index };
            (parser.remaining().get(remaining_index)?, remaining_index)
        };
        match token.token {
            Token::LineBreak | Token::ParagraphBreak => {
                saw_break = true;
                steps += 1;
            }
            Token::Whitespace => steps += 1,
            Token::LeftBlock => {
                if !saw_break {
                    return None;
                }
                let head = source.get(token.span_end()..)?;
                let name_end = head
                    .find(|character: char| character.is_whitespace() || character == ']')
                    .unwrap_or(head.len());
                let base = head[..name_end].strip_suffix('_')?;
                if !(base.eq_ignore_ascii_case("span") || base.eq_ignore_ascii_case("a"))
                {
                    return None;
                }
                let mut probe = parser.clone();
                probe.step_to_remaining(remaining_index);
                let rule = crate::parsing::rule::impls::RULE_BLOCK;
                return rule.try_consume(&mut probe).ok().map(|_| steps);
            }
            _ => return None,
        }
        index += 1;
    }
}

/// Live Wikidot's span rule deletes the whitespace run after a scored
/// `[[/span]]` or `[[/a]]` when that run starts with a newline, before the
/// list, definition, table, alignment, tabview and center rules look for a
/// line start. Returns the tokens to skip when the next line begins one of
/// those constructs; earlier line rules (quote, heading, rule lines) and
/// plain text keep their existing handling.
pub(super) fn wikidot_source_ends_with_anchor_close_ws(source: &str) -> bool {
    let trimmed = source.trim_end_matches([' ', '\t', '\r', '\n']);
    trimmed
        .len()
        .checked_sub(6)
        .is_some_and(|start| trimmed.as_bytes()[start..].eq_ignore_ascii_case(b"[[/a]]"))
}

pub(super) fn wikidot_scored_anchor_close_before_eof_ws(parser: &Parser<'_, '_>) -> bool {
    let source = parser.full_text().inner();
    let start = parser.current().span_start();
    let before = source.get(..start).unwrap_or("");
    let ends_with_anchor_close = before
        .len()
        .checked_sub(6)
        .is_some_and(|idx| before.as_bytes()[idx..].eq_ignore_ascii_case(b"[[/a]]"));
    if !ends_with_anchor_close {
        return false;
    }
    std::iter::once(parser.current())
        .chain(parser.remaining().iter())
        .all(|token| {
            matches!(
                token.token,
                Token::Whitespace
                    | Token::LineBreak
                    | Token::ParagraphBreak
                    | Token::InputEnd
            )
        })
}

pub(super) fn wikidot_scored_close_joins_late_line(
    parser: &Parser<'_, '_>,
) -> Option<usize> {
    let source = parser.full_text().inner();
    let start = parser.current().span_start();
    if !source.get(..start)?.ends_with("]]") {
        return None;
    }
    let tokens = std::iter::once(parser.current()).chain(parser.remaining().iter());
    let mut steps = 0;
    let mut window = tokens.skip_while(|token| {
        let skip = matches!(
            token.token,
            Token::LineBreak | Token::ParagraphBreak | Token::Whitespace
        );
        if skip {
            steps += 1;
        }
        skip
    });
    let first = window.next()?;
    let second = window.next().map(|token| token.token);
    let late = match first.token {
        Token::BulletItem | Token::NumberedItem | Token::Colon | Token::Equals => {
            second == Some(Token::Whitespace)
        }
        Token::TableColumn
        | Token::TableColumnRight
        | Token::TableColumnCenter
        | Token::TableColumnTitle => true,
        Token::LeftBlock => {
            let head = source.get(first.span_end()..)?;
            let name_end = head
                .find(|c: char| c.is_whitespace() || c == ']')
                .unwrap_or(head.len());
            let name = &head[..name_end];
            ["=", "==", "<", ">", "tabview", "tabs"]
                .iter()
                .any(|late| name.eq_ignore_ascii_case(late))
        }
        _ => false,
    };
    late.then_some(steps)
}

/// BRIEF-MF65b: in the escaped region (after a numbered lost-owner
/// formation closed its enclosing numbered list), a bare `[[/li]]`,
/// `[[/ol]]` or `[[/ul]]` alone on its line is a silent no-op in live.
/// Returns the byte one past the line's `]]` when the current line is one.
pub(super) fn wikidot_tail_stray_closer_line<'r, 't>(
    parser: &Parser<'r, 't>,
) -> Option<usize> {
    let source = parser.full_text().inner();
    let start = parser.current().span_start();
    let prefix = source.get(..start)?;
    let suffix = source.get(start..)?;
    let line_start = prefix.rfind('\n').map_or(0, |offset| offset + 1);
    let line_end = suffix
        .find('\n')
        .map_or(source.len(), |offset| start + offset);
    let raw = source.get(line_start..line_end)?;
    let line = raw.trim_matches([' ', '\t']);
    let inner = line
        .strip_prefix("[[/")
        .and_then(|inner| inner.strip_suffix("]]"))
        .map(str::trim);
    let is_stray = matches!(inner, Some(name)
        if name.eq_ignore_ascii_case("li")
            || name.eq_ignore_ascii_case("ol")
            || name.eq_ignore_ascii_case("ul"));
    if !is_stray {
        return None;
    }
    let lead = raw.len() - raw.trim_start_matches([' ', '\t']).len();
    Some(line_start + lead + line.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paragraph(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            elements,
            AttributeMap::new(),
        )))
    }

    fn anchor_close() -> Element<'static> {
        Element::Partial(PartialElement::InlineAnchorClose(Box::new(cow!("[[/a]]"))))
    }

    #[test]
    fn distant_scored_close_lowering_scans_trailing_close_paragraphs() {
        let mut distant_attributes = AttributeMap::new();
        distant_attributes.insert_raw(cow!("data-ftml-distant-scored-close"), cow!(""));
        let distant_open =
            Element::Partial(PartialElement::InlineAnchorOpen(distant_attributes, None));
        let mut elements = vec![
            paragraph(vec![distant_open, anchor_close()]),
            paragraph(vec![text!("para"), anchor_close()]),
        ];

        lower_wikidot_unsplit_and_distant_scored_anchors(&mut elements);

        assert_eq!(elements.len(), 2);
        assert!(matches!(elements[0], Element::Container(_)));
        assert_eq!(elements[1], text!("para"));
    }

    #[test]
    fn unsplit_scored_anchor_unwraps_paragraph_with_terminal_closes() {
        let mut attrs = AttributeMap::new();
        attrs.insert_raw(cow!("data-ftml-unsplit-scored-anchor"), cow!(""));
        attrs.insert_raw(
            cow!(crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE),
            cow!(""),
        );
        let mut elements = vec![paragraph(vec![
            Element::Partial(PartialElement::InlineAnchorOpen(attrs, None)),
            text!("inner"),
            anchor_close(),
            anchor_close(),
        ])];

        lower_wikidot_unsplit_and_distant_scored_anchors(&mut elements);

        assert_eq!(elements.len(), 3);
        assert!(
            elements
                .iter()
                .all(|element| !matches!(element, Element::Container(_)))
        );
    }

    #[test]
    fn unscored_outer_blockquote_inner_scored_lowers_paragraph_shape() {
        let mut scored_attributes = AttributeMap::new();
        scored_attributes.insert(
            crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE,
            cow!(""),
        );
        let scored_open =
            Element::Partial(PartialElement::InlineAnchorOpen(scored_attributes, None));
        let inner_paragraph = paragraph(vec![
            scored_open,
            text!("inner"),
            anchor_close(),
            text!("continuation"),
            anchor_close(),
        ]);
        let mut pair = vec![
            paragraph(Vec::new()),
            Element::Container(Box::new(Container::new(
                ContainerType::Blockquote,
                vec![inner_paragraph],
                AttributeMap::new(),
            ))),
        ];

        assert!(lower_wikidot_unscored_outer_bq_inner_scored(
            &mut pair,
            &AttributeMap::new(),
            None,
        ));
    }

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

    fn scored_open() -> Element<'static> {
        let mut attrs = AttributeMap::new();
        attrs.insert_raw(
            cow!(crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE),
            cow!(""),
        );
        Element::Partial(PartialElement::InlineAnchorOpen(attrs, None))
    }

    fn unscored_open() -> Element<'static> {
        Element::Partial(PartialElement::InlineAnchorOpen(AttributeMap::new(), None))
    }

    fn span_open(scored: bool) -> Element<'static> {
        let mut attrs = AttributeMap::new();
        if scored {
            attrs.insert_raw(cow!("data-ftml-score-span"), cow!(""));
        }
        Element::Partial(PartialElement::InlineSpanOpen(
            attrs,
            Box::new(cow!("[[span_]]")),
            false,
        ))
    }

    fn deflist_item(
        key: &'static str,
        value_elements: Vec<Element<'static>>,
    ) -> crate::tree::DefinitionListItem<'static> {
        crate::tree::DefinitionListItem {
            key_string: cow!(key),
            key_elements: vec![text!(key)],
            value_elements,
        }
    }

    fn native_list(ltype: ListType, items: Vec<ListItem<'static>>) -> Element<'static> {
        Element::List {
            ltype,
            attributes: AttributeMap::new(),
            items: Box::new(items),
            wikidot_explicit_block: false,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }
    }

    fn list_item(elements: Vec<Element<'static>>) -> ListItem<'static> {
        ListItem::Elements {
            elements: Box::new(elements),
            attributes: AttributeMap::new(),
        }
    }

    fn table_with_anchor(table_type: crate::tree::TableType) -> Element<'static> {
        Element::Table(Box::new(crate::tree::Table {
            table_type,
            attributes: AttributeMap::new(),
            rows: vec![crate::tree::TableRow {
                attributes: AttributeMap::new(),
                cells: vec![crate::tree::TableCell {
                    header: false,
                    column_span: std::num::NonZeroU32::new(1).unwrap(),
                    align: None,
                    attributes: AttributeMap::new(),
                    elements: vec![Element::Anchor {
                        elements: Box::new(Vec::new()),
                        attributes: AttributeMap::new(),
                        target: None,
                    }],
                }],
            }],
        }))
    }

    fn tab(
        label: &'static str,
        elements: Vec<Element<'static>>,
    ) -> crate::tree::Tab<'static> {
        crate::tree::Tab {
            label: cow!(label),
            elements,
            wikidot_label_spans: Vec::new(),
            wikidot_row_cut: None,
        }
    }

    #[test]
    fn unsplit_and_distant_anchor_lowering_trims_and_strips_markers() {
        let mut distant_attrs = AttributeMap::new();
        distant_attrs.insert_raw(cow!("data-ftml-distant-scored-close"), cow!(""));
        let distant_open =
            Element::Partial(PartialElement::InlineAnchorOpen(distant_attrs, None));
        let mut elements = vec![paragraph(vec![
            unscored_open(),
            text!("word "),
            distant_open,
        ])];
        lower_wikidot_unsplit_and_distant_scored_anchors(&mut elements);
        assert!(matches!(
            &elements[0],
            Element::Container(c)
                if c.elements().iter().any(|e| matches!(e, Element::Text(t) if t == "word"))
                    && c.elements().iter().any(is_anchor_close)
        ));

        let mut attrs = AttributeMap::new();
        attrs.insert_raw(cow!("data-ftml-unsplit-scored-anchor"), cow!(""));
        attrs.insert_raw(
            cow!(crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE),
            cow!(""),
        );
        let open = Element::Partial(PartialElement::InlineAnchorOpen(attrs, None));
        let mut elements = vec![paragraph(vec![open])];
        lower_wikidot_unsplit_and_distant_scored_anchors(&mut elements);
        assert!(matches!(
            &elements[0],
            Element::Container(c)
                if c.elements().first().is_some_and(|e| matches!(
                    e,
                    Element::Partial(PartialElement::InlineAnchorOpen(attrs, _))
                        if attrs.get().is_empty()
                ))
        ));
    }

    #[test]
    fn split_scored_anchor_helpers_cover_early_returns_and_markers() {
        let page_info = crate::data::PageInfo::dummy();
        let settings = crate::settings::WikitextSettings::from_mode(
            crate::settings::WikitextMode::Page,
            crate::layout::Layout::Wikidot,
        );
        let tokenization = crate::tokenize("abc");
        let custom = tokenization.with_tokens(vec![crate::parsing::ExtractedToken::new(
            Token::LineBreak,
            "b",
            1..2,
        )]);
        let parser = Parser::new(&custom, &page_info, &settings);
        let mut stack = ParagraphStack::new_wikidot();
        maybe_push_wikidot_split_scored_anchor_list_break(&parser, &mut stack, 10);
        assert!(stack.current_empty());

        assert!(!wikidot_list_ends_with_split_scored_anchor_tail(
            "before[[/a]]tail\n[[/a]]"
        ));
        assert!(!ends_with_wikidot_scored_anchor(&[
            text!("x"),
            anchor_close(),
        ]));

        let _ = span_open(false);
        let mut elements = vec![Element::LineBreak, span_open(true)];
        strip_wikidot_scored_inline_markers(&mut elements);
        assert!(matches!(
            elements.as_slice(),
            [Element::Partial(PartialElement::InlineSpanOpen(attrs, _, _))]
                if !attrs.get().contains_key("data-ftml-score-span")
        ));

        let mut elements = vec![text!("\na\n"), text!("b")];
        trim_wikidot_scored_div_anchor_newlines(&mut elements);
        assert_eq!(elements, vec![text!("a"), text!("b")]);

        let unwrapped = unwrap_single_paragraph(vec![paragraph(vec![text!("inner")])]);
        assert_eq!(unwrapped, vec![text!("inner")]);
    }

    #[test]
    fn align_literal_tags_cover_all_alignments() {
        assert_eq!(
            align_literal_tags(crate::tree::Alignment::Center),
            ("[[=]]", "[[/=]]")
        );
        assert_eq!(
            align_literal_tags(crate::tree::Alignment::Right),
            ("[[>]]", "[[/>]]")
        );
        assert_eq!(
            align_literal_tags(crate::tree::Alignment::Left),
            ("[[<]]", "[[/<]]")
        );
        assert_eq!(
            align_literal_tags(crate::tree::Alignment::Justify),
            ("[[==]]", "[[/==]]")
        );
    }

    #[test]
    fn inspect_trailing_open_anchor_and_close_helpers() {
        let mut literal_attrs = AttributeMap::new();
        literal_attrs.insert_raw(cow!("data-ftml-literal-nested-anchor"), cow!(""));
        let literal_open =
            Element::Partial(PartialElement::InlineAnchorOpen(literal_attrs, None));
        assert!(inspect_trailing_open_anchor(&[literal_open, text!("x")]).is_none());
        assert!(inspect_trailing_open_anchor(&[unscored_open(), text!("x")]).is_some());
        assert!(
            inspect_trailing_open_anchor(&[unscored_open(), unscored_open(), text!("x")])
                .is_none()
        );
        let depth_drop = [
            container(
                ContainerType::Blockquote,
                vec![scored_open(), text!("tail")],
            ),
            paragraph(vec![text!("continuation")]),
        ];
        assert_eq!(
            inspect_scored_depth_drop_chain(&depth_drop).map(|(depth, _, _)| depth),
            Some(1)
        );
        assert!(
            para_anchor_close_before_continuation(&[
                text!("a"),
                anchor_close(),
                anchor_close(),
                Element::LineBreak,
                text!("b"),
            ])
            .is_none()
        );
        assert!(!elements_contain_anchor(&[text!("x")]));
    }

    #[test]
    fn blockquote_joins_flattens_div_and_definition_lists() {
        let mut elements = vec![container(
            ContainerType::Blockquote,
            vec![container(
                ContainerType::Div,
                vec![text!("pre"), scored_open(), paragraph(vec![text!("p")])],
            )],
        )];
        lower_wikidot_blockquote_scored_anchor_joins(&mut elements, false);
        assert!(matches!(
            &elements[0],
            Element::Container(bq)
                if matches!(
                    bq.elements(),
                    [Element::Container(div)] if div.ctype() == ContainerType::Div
                        && matches!(
                            div.elements(),
                            [Element::Container(p)] if p.ctype() == ContainerType::Paragraph
                                && p.elements().iter().any(|e| matches!(e, Element::Text(t) if t == "p"))
                        )
                )
        ));

        let mut elements = vec![
            Element::DefinitionList(vec![deflist_item("k", vec![text!("v")])]),
            scored_open(),
            text!("x"),
            anchor_close(),
            Element::LineBreak,
        ];
        lower_wikidot_blockquote_scored_anchor_joins(&mut elements, true);
        assert!(matches!(
            &elements[0],
            Element::DefinitionList(items)
                if items[0].value_elements.len() == 4
        ));

        let mut elements = vec![
            Element::DefinitionList(vec![deflist_item(
                "k",
                vec![scored_open(), text!("v"), anchor_close()],
            )]),
            paragraph(vec![text!("cont")]),
        ];
        lower_wikidot_blockquote_scored_anchor_joins(&mut elements, true);
        assert!(matches!(
            &elements[0],
            Element::DefinitionList(items)
                if items[0].value_elements.iter().any(|e| matches!(e, Element::Text(t) if t == "cont"))
        ));
    }

    #[test]
    fn blockquote_joins_merges_native_lists_and_paragraphs() {
        let mut elements = vec![
            native_list(ListType::Bullet, vec![list_item(vec![text!("a")])]),
            scored_open(),
            text!("x"),
            anchor_close(),
            Element::LineBreak,
        ];
        lower_wikidot_blockquote_scored_anchor_joins(&mut elements, true);
        assert!(matches!(
            &elements[0],
            Element::List { items, .. }
                if matches!(items.last(), Some(ListItem::Elements { elements, .. }) if elements.len() == 4)
        ));

        let mut elements = vec![
            native_list(
                ListType::Bullet,
                vec![list_item(vec![scored_open(), text!("a"), anchor_close()])],
            ),
            paragraph(vec![text!("cont")]),
            native_list(ListType::Bullet, vec![list_item(vec![text!("b")])]),
        ];
        lower_wikidot_blockquote_scored_anchor_joins(&mut elements, true);
        assert!(matches!(
            &elements[0],
            Element::List { items, .. } if items.len() == 2
        ));

        let mut malformed = vec![
            paragraph(vec![text!("outer")]),
            scored_open(),
            anchor_close(),
            scored_open(),
            anchor_close(),
            anchor_close(),
        ];
        lower_wikidot_blockquote_scored_anchor_joins(&mut malformed, true);
        assert_eq!(malformed.len(), 6);
    }

    #[test]
    fn scored_anchor_joins_and_helpers_cover_checked_parser_spans() {
        let mut definition = vec![
            Element::DefinitionList(vec![deflist_item("k", vec![text!("v")])]),
            scored_open(),
            text!("x"),
            anchor_close(),
        ];
        lower_wikidot_blockquote_scored_anchor_joins(&mut definition, true);
        assert!(matches!(
            &definition[0],
            Element::DefinitionList(items) if items[0].value_elements.len() == 4
        ));

        let mut list = vec![
            native_list(ListType::Bullet, vec![list_item(vec![text!("v")])]),
            scored_open(),
            text!("x"),
            anchor_close(),
        ];
        lower_wikidot_blockquote_scored_anchor_joins(&mut list, true);
        assert!(matches!(
            &list[0],
            Element::List {
                items,
                ..
            } if matches!(
                items.last(),
                Some(ListItem::Elements { elements, .. }) if elements.len() == 4
            )
        ));

        let mut other = text!("x");
        assert!(last_definition_list_item_mut(&mut other).is_none());
        assert!(last_native_list_item_elements_mut(&mut other).is_none());
        let mut sublist = native_list(
            ListType::Bullet,
            vec![ListItem::SubList {
                element: Box::new(text!("sub")),
            }],
        );
        assert!(last_native_list_item_elements_mut(&mut sublist).is_none());

        let page_info = crate::data::PageInfo::dummy();
        let legacy = crate::settings::WikitextSettings::from_mode(
            crate::settings::WikitextMode::Page,
            crate::layout::Layout::Wikidot,
        );
        let tokenization = crate::tokenize("x[[aé");
        let custom = tokenization.with_tokens(vec![crate::parsing::ExtractedToken::new(
            Token::LeftBlock,
            "[[a_",
            1..5,
        )]);
        let parser = Parser::new(&custom, &page_info, &legacy);
        assert!(!wikidot_scored_alias_open_here(&parser));

        let source = "prefix\n  [[/ul]]\ntail";
        let tokenization = crate::tokenize(source);
        let custom = tokenization.with_tokens(vec![crate::parsing::ExtractedToken::new(
            Token::Other,
            "",
            9..9,
        )]);
        let parser = Parser::new(&custom, &page_info, &legacy);
        assert_eq!(wikidot_tail_stray_closer_line(&parser), Some(16));

        let tokenization = crate::tokenize("abc");
        let custom = tokenization.with_tokens(vec![crate::parsing::ExtractedToken::new(
            Token::Other,
            "",
            99..99,
        )]);
        let parser = Parser::new(&custom, &page_info, &legacy);
        assert_eq!(wikidot_tail_stray_closer_line(&parser), None);
    }

    #[test]
    fn blockquote_joins_nonmatching_tail_scales_linearly() {
        use std::time::{Duration, Instant};

        let elapsed = |len: usize| -> (Duration, usize) {
            let mut best = None;
            let mut final_len = 0;
            for _ in 0..3 {
                let mut elements = Vec::with_capacity(len + 1);
                elements.push(Element::DefinitionList(vec![deflist_item(
                    "k",
                    vec![text!("v")],
                )]));
                elements.extend((0..len).map(|_| text!("x")));
                let start = Instant::now();
                lower_wikidot_blockquote_scored_anchor_joins(&mut elements, true);
                let took = start.elapsed();
                final_len = elements.len();
                best = Some(best.map_or(took, |current: Duration| current.min(took)));
            }
            (best.unwrap(), final_len)
        };

        let (small, small_len) = elapsed(12_000);
        let (large, large_len) = elapsed(24_000);
        assert_eq!(small_len, 12_001);
        assert_eq!(large_len, 24_001);
        assert!(
            large < small * 3 + Duration::from_millis(100),
            "doubling nonmatching input grew from {small:?} to {large:?}"
        );
    }

    #[test]
    fn blockquote_joins_note_literal_collapses_all_followers() {
        let note = || {
            container(
                ContainerType::Note,
                vec![scored_open(), text!("inner"), anchor_close()],
            )
        };
        let mut elements = vec![
            note(),
            Element::LineBreak,
            text!("tail"),
            Element::HorizontalRule,
        ];
        lower_wikidot_blockquote_scored_anchor_joins(&mut elements, true);
        assert!(matches!(
            &elements[0],
            Element::Container(p)
                if p.ctype() == ContainerType::Paragraph
                    && p.elements().iter().any(|e| matches!(e, Element::Text(t) if t == "[[note]]"))
        ));

        let mut elements = vec![note(), paragraph(vec![text!("p")])];
        lower_wikidot_blockquote_scored_anchor_joins(&mut elements, true);
        assert!(matches!(
            &elements[0],
            Element::Container(p)
                if p.ctype() == ContainerType::Paragraph
                    && p.elements().iter().any(|e| matches!(e, Element::Text(t) if t == "p"))
        ));

        let mut elements = vec![note(), text!("tail"), Element::HorizontalRule];
        lower_wikidot_blockquote_scored_anchor_joins(&mut elements, true);
        assert!(matches!(
            &elements[0],
            Element::Container(p)
                if p.ctype() == ContainerType::Paragraph
                    && p.elements().iter().any(|e| matches!(e, Element::Text(t) if t == "tail"))
        ));
    }

    #[test]
    fn blockquote_joins_literalizes_div_align_and_scored_div() {
        let mut attrs = AttributeMap::new();
        attrs.insert_raw(cow!("class"), cow!("x"));
        let mut elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Div,
            vec![scored_open(), text!("inner"), anchor_close()],
            attrs,
        )))];
        lower_wikidot_blockquote_scored_anchor_joins(&mut elements, true);
        assert!(matches!(&elements[0], Element::Container(_)));

        let mut elements = vec![container(
            ContainerType::Align(crate::tree::Alignment::Center),
            vec![scored_open(), text!("x"), anchor_close()],
        )];
        lower_wikidot_blockquote_scored_anchor_joins(&mut elements, true);
        assert!(matches!(&elements[0], Element::Text(t) if t == "[[=]]"));

        let mut attrs = AttributeMap::new();
        attrs.insert_raw(cow!(crate::tree::WIKIDOT_SCORED_DIV_MARKER), cow!(""));
        let mut elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Div,
            vec![scored_open(), text!("\na\n"), anchor_close()],
            attrs,
        )))];
        lower_wikidot_blockquote_scored_anchor_joins(&mut elements, true);
        assert!(
            elements
                .iter()
                .any(|e| matches!(e, Element::Text(t) if t == "a"))
        );
    }

    #[test]
    fn blockquote_joins_dissolves_advanced_table_and_prefixes() {
        let mut elements = vec![
            text!("pre"),
            scored_open(),
            text!("x"),
            anchor_close(),
            Element::LineBreak,
            table_with_anchor(crate::tree::TableType::Advanced),
        ];
        lower_wikidot_blockquote_scored_anchor_joins(&mut elements, true);
        assert!(matches!(
            &elements[0],
            Element::Container(p) if p.ctype() == ContainerType::Paragraph
        ));

        let mut elements = vec![
            scored_open(),
            anchor_close(),
            container(
                ContainerType::Align(crate::tree::Alignment::Center),
                vec![text!("x")],
            ),
        ];
        lower_wikidot_blockquote_scored_anchor_joins(&mut elements, true);
        assert!(
            elements
                .iter()
                .any(|e| matches!(e, Element::Text(t) if t == "[[/=]]"))
        );

        let mut elements = vec![
            text!("pre"),
            scored_open(),
            anchor_close(),
            Element::LineBreak,
            container(
                ContainerType::Align(crate::tree::Alignment::Center),
                vec![text!("x")],
            ),
        ];
        lower_wikidot_blockquote_scored_anchor_joins(&mut elements, true);
        assert!(matches!(
            &elements[0],
            Element::Container(p) if p.ctype() == ContainerType::Paragraph
        ));
    }

    #[test]
    fn blockquote_joins_dissolves_tabview_list_and_deflist_tails() {
        let mut elements = vec![
            scored_open(),
            anchor_close(),
            Element::TabView(vec![
                crate::tree::TabViewItem::Tab(tab(
                    "one",
                    vec![paragraph(vec![text!("a")])],
                )),
                crate::tree::TabViewItem::Remote(tab("two", vec![text!("b")])),
                crate::tree::TabViewItem::Content(vec![text!("c")]),
            ]),
        ];
        lower_wikidot_blockquote_scored_anchor_joins(&mut elements, true);
        assert!(
            elements
                .iter()
                .any(|e| matches!(e, Element::Text(t) if t == "[[tabview]]"))
        );
        assert!(
            elements
                .iter()
                .any(|e| matches!(e, Element::Text(t) if t == "[[/tabview]]"))
        );

        let mut elements = vec![
            scored_open(),
            anchor_close(),
            native_list(
                ListType::Bullet,
                vec![list_item(vec![text!("a")]), list_item(vec![text!("b")])],
            ),
        ];
        lower_wikidot_blockquote_scored_anchor_joins(&mut elements, true);
        assert!(
            elements
                .iter()
                .any(|e| matches!(e, Element::Text(t) if t == "* "))
        );

        let mut elements = vec![
            scored_open(),
            anchor_close(),
            native_list(ListType::Numbered, vec![list_item(vec![text!("a")])]),
        ];
        lower_wikidot_blockquote_scored_anchor_joins(&mut elements, true);
        assert!(
            elements
                .iter()
                .any(|e| matches!(e, Element::Text(t) if t == "# "))
        );

        let mut elements = vec![
            scored_open(),
            anchor_close(),
            Element::DefinitionList(vec![
                deflist_item("k1", vec![text!("v1")]),
                deflist_item("k2", vec![text!("v2")]),
            ]),
        ];
        lower_wikidot_blockquote_scored_anchor_joins(&mut elements, true);
        assert!(
            elements
                .iter()
                .any(|e| matches!(e, Element::Text(t) if t == " : "))
        );
    }

    #[test]
    fn table_scored_inline_swallow_hoists_from_blockquote_and_drains_tail() {
        let mut inner = vec![
            table_with_anchor(crate::tree::TableType::Simple),
            scored_open(),
            anchor_close(),
            container(ContainerType::Blockquote, vec![text!("bq")]),
            text!("after"),
        ];
        let mut elements = vec![container(ContainerType::Blockquote, inner.clone())];
        let hoisted = lower_wikidot_table_scored_inline_swallow(&mut elements, false);
        assert!(hoisted.is_empty());
        assert!(
            elements
                .iter()
                .any(|e| matches!(e, Element::Text(t) if t == "after"))
        );

        inner = vec![
            table_with_anchor(crate::tree::TableType::Simple),
            scored_open(),
            anchor_close(),
            text!("tail"),
        ];
        let mut elements = vec![container(ContainerType::Blockquote, inner)];
        let hoisted = lower_wikidot_table_scored_inline_swallow(&mut elements, false);
        assert!(hoisted.is_empty());
        assert!(matches!(
            &elements[0],
            Element::Container(bq) if bq.elements().len() == 1
        ));
    }

    #[test]
    fn deflist_div_breaks_split_scored_and_unscored_values() {
        let mut attrs = AttributeMap::new();
        attrs.insert_raw(cow!(crate::tree::WIKIDOT_SCORED_DIV_MARKER), cow!(""));
        let scored_div = || {
            Element::Container(Box::new(Container::new(
                ContainerType::Div,
                vec![text!("a"), Element::LineBreak, text!("b")],
                attrs.clone(),
            )))
        };
        let mut elements = vec![Element::DefinitionList(vec![
            deflist_item("k1", vec![scored_div()]),
            deflist_item("k2", vec![text!("v")]),
        ])];
        lower_wikidot_deflist_div_breaks(&mut elements);
        assert!(elements.len() >= 2);

        let mut elements = vec![
            Element::DefinitionList(vec![deflist_item("k", vec![scored_div()])]),
            paragraph(vec![text!("next")]),
        ];
        lower_wikidot_deflist_div_breaks(&mut elements);
        assert!(
            elements
                .iter()
                .any(|e| matches!(e, Element::Text(t) if t == "next"))
        );

        let unscored_div = || {
            Element::Container(Box::new(Container::new(
                ContainerType::Div,
                vec![paragraph(vec![text!("p")])],
                AttributeMap::new(),
            )))
        };
        let mut elements = vec![
            Element::DefinitionList(vec![deflist_item("k", vec![unscored_div()])]),
            paragraph(vec![text!("next")]),
        ];
        lower_wikidot_deflist_div_breaks(&mut elements);
        assert!(
            elements
                .iter()
                .any(|e| matches!(e, Element::Text(t) if t == "next"))
        );

        // Unscored div value with a trailing item: the div body leaks out
        // and the trailing item resumes as its own definition list
        // (rc295-09 shape at this lowering stage).
        let mut elements = vec![Element::DefinitionList(vec![
            deflist_item("k1", vec![unscored_div()]),
            deflist_item("k2", vec![text!("v2")]),
        ])];
        lower_wikidot_deflist_div_breaks(&mut elements);
        assert_eq!(elements.len(), 4);
        assert!(matches!(
            &elements[1],
            Element::Container(p) if p.ctype() == ContainerType::Paragraph
        ));
        assert!(matches!(elements[2], Element::LineBreak));
        assert!(matches!(
            &elements[3],
            Element::DefinitionList(items)
                if items.len() == 1 && items[0].key_string == "k2"
        ));
    }

    #[test]
    fn merge_scored_anchor_html_paragraphs_extends_first() {
        let mut elements = vec![
            paragraph(vec![scored_open(), text!("a"), anchor_close()]),
            paragraph(vec![
                Element::Html {
                    contents: Box::new(cow!("<b>")),
                    index: None,
                    attributes: AttributeMap::new(),
                },
                text!("b"),
            ]),
        ];
        merge_wikidot_scored_anchor_html_paragraphs(&mut elements);
        assert!(matches!(
            &elements[0],
            Element::Container(p)
                if p.elements().iter().any(|e| matches!(e, Element::Html { .. }))
        ));
        assert_eq!(elements.len(), 1);
    }

    #[test]
    fn anchor_table_and_tail_fixes_lower_outer_and_drop_closes() {
        let mut elements = vec![
            paragraph(vec![unscored_open()]),
            table_with_anchor(crate::tree::TableType::Advanced),
            unscored_open(),
            text!("x"),
            Element::LineBreak,
            Element::DefinitionList(Vec::new()),
            unscored_open(),
        ];
        lower_wikidot_anchor_table_and_tail_fixes(&mut elements);
        assert!(matches!(
            &elements[0],
            Element::Container(p)
                if matches!(p.elements(), [Element::Anchor { .. }])
        ));
        assert!(matches!(
            elements.last(),
            Some(Element::Partial(PartialElement::InlineAnchorOpen(..)))
        ));

        let mut elements = vec![
            unscored_open(),
            table_with_anchor(crate::tree::TableType::Advanced),
            unscored_open(),
            text!("x"),
            Element::LineBreak,
            Element::DefinitionList(Vec::new()),
            paragraph(vec![unscored_open()]),
        ];
        lower_wikidot_anchor_table_and_tail_fixes(&mut elements);
        assert!(matches!(elements[0], Element::Anchor { .. }));
    }

    #[test]
    fn anchor_table_tail_fixes_lower_scored_anchor_holder_paragraphs() {
        let mut elements = vec![
            paragraph(vec![scored_open()]),
            table_with_anchor(crate::tree::TableType::Advanced),
            paragraph(vec![text!("tail"), anchor_close()]),
        ];
        lower_wikidot_anchor_table_and_tail_fixes(&mut elements);
        assert!(matches!(
            &elements[0],
            Element::Container(p)
                if matches!(p.elements(), [Element::Anchor { .. }])
        ));
        assert!(matches!(
            &elements[2],
            Element::Container(p)
                if p.elements().iter().all(|e| !is_anchor_close(e))
        ));

        let mut elements = vec![
            scored_open(),
            table_with_anchor(crate::tree::TableType::Advanced),
            paragraph(vec![text!("tail"), anchor_close()]),
        ];
        lower_wikidot_anchor_table_and_tail_fixes(&mut elements);
        assert!(matches!(elements[0], Element::Anchor { .. }));
        assert!(matches!(
            &elements[2],
            Element::Container(p)
                if p.elements().iter().all(|e| !is_anchor_close(e))
        ));
    }

    #[test]
    fn unscored_outer_bq_inner_scored_lowers_case_a_and_b() {
        assert!(!lower_wikidot_unscored_outer_bq_inner_scored(
            &mut [],
            &AttributeMap::new(),
            None,
        ));
        assert!(!lower_wikidot_unscored_outer_bq_inner_scored(
            &mut [Element::LineBreak, Element::LineBreak],
            &AttributeMap::new(),
            None,
        ));

        let mut pair = vec![
            paragraph(vec![text!("outer")]),
            container(
                ContainerType::Blockquote,
                vec![
                    paragraph(vec![scored_open(), text!("inner"), anchor_close()]),
                    container(
                        ContainerType::Blockquote,
                        vec![paragraph(vec![text!("child"), anchor_close()])],
                    ),
                ],
            ),
        ];
        assert!(lower_wikidot_unscored_outer_bq_inner_scored(
            &mut pair,
            &AttributeMap::new(),
            None,
        ));
        assert!(matches!(
            &pair[1],
            Element::Container(bq) if bq.elements().len() == 4
        ));

        let mut bare_pair = vec![
            paragraph(vec![text!("outer")]),
            container(
                ContainerType::Blockquote,
                vec![
                    scored_open(),
                    text!("inner"),
                    anchor_close(),
                    container(
                        ContainerType::Blockquote,
                        vec![paragraph(vec![text!("child"), anchor_close()])],
                    ),
                ],
            ),
        ];
        assert!(lower_wikidot_unscored_outer_bq_inner_scored(
            &mut bare_pair,
            &AttributeMap::new(),
            None,
        ));
        assert!(matches!(
            &bare_pair[1],
            Element::Container(bq) if bq.elements().len() == 4
        ));

        let mut short_pair = vec![
            paragraph(vec![text!("p")]),
            container(
                ContainerType::Blockquote,
                vec![scored_open(), anchor_close(), anchor_close()],
            ),
        ];
        assert!(!lower_wikidot_unscored_outer_bq_inner_scored(
            &mut short_pair,
            &AttributeMap::new(),
            None,
        ));

        let mut nested_middle_pair = vec![
            paragraph(vec![text!("p")]),
            container(
                ContainerType::Blockquote,
                vec![
                    scored_open(),
                    anchor_close(),
                    scored_open(),
                    anchor_close(),
                    anchor_close(),
                ],
            ),
        ];
        assert!(!lower_wikidot_unscored_outer_bq_inner_scored(
            &mut nested_middle_pair,
            &AttributeMap::new(),
            None,
        ));

        let mut unmatched_pair = vec![
            paragraph(vec![text!("outer")]),
            container(
                ContainerType::Blockquote,
                vec![
                    text!("not scored"),
                    container(
                        ContainerType::Blockquote,
                        vec![paragraph(vec![text!("child"), anchor_close()])],
                    ),
                ],
            ),
        ];
        assert!(!lower_wikidot_unscored_outer_bq_inner_scored(
            &mut unmatched_pair,
            &AttributeMap::new(),
            None,
        ));

        let mut pair = vec![
            paragraph(vec![text!("p")]),
            container(
                ContainerType::Blockquote,
                vec![scored_open(), anchor_close(), text!("cont"), anchor_close()],
            ),
        ];
        assert!(lower_wikidot_unscored_outer_bq_inner_scored(
            &mut pair,
            &AttributeMap::new(),
            None,
        ));
        assert!(matches!(
            &pair[1],
            Element::Container(bq) if bq.elements().len() == 5
        ));
    }

    #[test]
    fn cross_blockquote_anchors_lowers_leading_runs_and_paragraphs() {
        let mut elements = vec![
            scored_open(),
            text!("lead"),
            container(
                ContainerType::Blockquote,
                vec![paragraph(vec![
                    text!("a"),
                    anchor_close(),
                    Element::LineBreak,
                    text!("b"),
                ])],
            ),
        ];
        lower_wikidot_cross_blockquote_anchors(&mut elements);
        assert!(matches!(
            &elements[0],
            Element::Container(p)
                if p.ctype() == ContainerType::Paragraph
                    && p.elements().iter().any(|e| matches!(e, Element::Anchor { .. }))
        ));
        assert!(matches!(
            &elements[1],
            Element::Container(bq)
                if bq.elements().first().is_some_and(|e| matches!(e, Element::Anchor { .. }))
        ));

        let mut elements = vec![
            paragraph(vec![scored_open(), text!("pre")]),
            container(
                ContainerType::Blockquote,
                vec![paragraph(vec![text!("inner"), anchor_close()])],
            ),
        ];
        lower_wikidot_cross_blockquote_anchors(&mut elements);
        assert!(matches!(
            &elements[0],
            Element::Container(p)
                if p.elements().iter().any(|e| matches!(e, Element::Anchor { .. }))
        ));
        assert!(matches!(
            &elements[1],
            Element::Container(bq)
                if bq.elements().iter().any(|e| matches!(e, Element::Anchor { .. }))
        ));

        let mut elements = vec![
            container(
                ContainerType::Blockquote,
                vec![
                    container(ContainerType::Blockquote, vec![scored_open(), text!("x")]),
                    paragraph(vec![
                        text!("a"),
                        anchor_close(),
                        Element::LineBreak,
                        text!("b"),
                    ]),
                ],
            ),
            text!("tail"),
            text!("more"),
            paragraph(vec![text!("stop")]),
        ];
        lower_wikidot_cross_blockquote_anchors(&mut elements);
        assert!(matches!(
            &elements[1],
            Element::Container(p)
                if p.ctype() == ContainerType::Paragraph
                    && p.elements().len() == 2
        ));
    }

    #[test]
    fn depth_drop_chain_lowering_and_blockquote_tree_cases() {
        let attrs = AttributeMap::new();
        let mut chain = vec![container(
            ContainerType::Blockquote,
            vec![scored_open(), text!("x")],
        )];
        lower_scored_depth_drop_chain(&mut chain, 1, &attrs, None);
        assert_eq!(chain.len(), 2);
        assert!(matches!(chain[1], Element::Anchor { .. }));

        let mut elems = vec![
            container(
                ContainerType::Blockquote,
                vec![container(
                    ContainerType::Blockquote,
                    vec![scored_open(), text!("x")],
                )],
            ),
            paragraph(vec![text!("mid")]),
            container(
                ContainerType::Blockquote,
                vec![paragraph(vec![
                    text!("a"),
                    anchor_close(),
                    Element::LineBreak,
                    text!("b"),
                ])],
            ),
        ];
        assert!(lower_wikidot_blockquote_anchor_tree(&mut elems));
        assert!(matches!(
            &elems[1],
            Element::Container(p)
                if p.elements().iter().any(|e| matches!(e, Element::Anchor { .. }))
        ));

        let mut elems = vec![
            container(
                ContainerType::Blockquote,
                vec![container(
                    ContainerType::Blockquote,
                    vec![scored_open(), text!("x")],
                )],
            ),
            paragraph(vec![
                text!("a"),
                anchor_close(),
                Element::LineBreak,
                text!("b"),
            ]),
        ];
        assert!(lower_wikidot_blockquote_anchor_tree(&mut elems));
        assert_eq!(elems.len(), 2);
    }

    #[test]
    fn blockquote_anchor_tree_unscored_and_step_up_cases() {
        let mut elems = vec![
            container(
                ContainerType::Blockquote,
                vec![paragraph(vec![
                    unscored_open(),
                    text!("x"),
                    Element::LineBreak,
                ])],
            ),
            paragraph(vec![
                text!("a"),
                anchor_close(),
                Element::LineBreak,
                text!("b"),
            ]),
        ];
        assert!(!lower_wikidot_blockquote_anchor_tree(&mut elems));
        assert!(matches!(
            &elems[1],
            Element::Container(p)
                if p.elements().first().is_some_and(|e| matches!(e, Element::Anchor { .. }))
        ));

        let mut elems = vec![
            scored_open(),
            text!("lead"),
            container(
                ContainerType::Blockquote,
                vec![paragraph(vec![
                    text!("a"),
                    anchor_close(),
                    Element::LineBreak,
                    text!("b"),
                ])],
            ),
        ];
        assert!(!lower_wikidot_blockquote_anchor_tree(&mut elems));
        assert!(matches!(
            &elems[1],
            Element::Container(bq)
                if matches!(
                    bq.elements(),
                    [Element::Container(p)]
                        if !p.elements().iter().any(|e| is_anchor_close(e))
                )
        ));

        let mut elems = vec![
            unscored_open(),
            anchor_close(),
            scored_open(),
            text!("x"),
            container(
                ContainerType::Blockquote,
                vec![paragraph(vec![text!("x3"), anchor_close()])],
            ),
        ];
        assert!(!lower_wikidot_blockquote_anchor_tree(&mut elems));
        assert!(matches!(
            &elems[2],
            Element::Container(bq)
                if bq.elements().iter().any(|e| matches!(e, Element::Text(t) if t == "x3"))
        ));
    }

    #[test]
    fn blockquote_anchor_tree_second_and_sixth_anchor_cases() {
        let mut elems = vec![
            container(
                ContainerType::Blockquote,
                vec![unscored_open(), anchor_close(), scored_open(), text!("x")],
            ),
            paragraph(vec![text!("x3"), anchor_close()]),
        ];
        assert!(!lower_wikidot_blockquote_anchor_tree(&mut elems));
        assert!(matches!(elems.last(), Some(Element::Anchor { .. })));

        let mut elems = vec![
            paragraph(vec![
                unscored_open(),
                anchor_close(),
                scored_open(),
                text!("x"),
            ]),
            container(
                ContainerType::Blockquote,
                vec![paragraph(vec![text!("x3"), anchor_close()])],
            ),
        ];
        assert!(!lower_wikidot_blockquote_anchor_tree(&mut elems));
        assert!(matches!(
            &elems[1],
            Element::Container(bq)
                if bq.elements().iter().any(|e| matches!(e, Element::Anchor { .. }))
        ));
    }

    #[test]
    fn crossed_numbered_quote_rejects_sublist_and_alias_helpers_cover_early_returns() {
        let quote = container(
            ContainerType::Blockquote,
            vec![Element::List {
                ltype: ListType::Numbered,
                attributes: AttributeMap::new(),
                items: Box::new(vec![ListItem::SubList {
                    element: Box::new(text!("x")),
                }]),
                wikidot_explicit_block: false,
                wikidot_unclosed: false,
                wikidot_marker_head_spawn: false,
            }],
        );
        assert!(!wikidot_crossed_numbered_quote(&quote));

        let page_info = crate::data::PageInfo::dummy();
        let settings = crate::settings::WikitextSettings::from_mode(
            crate::settings::WikitextMode::Page,
            crate::layout::Layout::Wikijump,
        );
        let tokenization = crate::tokenize("\n");
        let custom = tokenization.with_tokens(vec![crate::parsing::ExtractedToken::new(
            Token::LineBreak,
            "\n",
            0..1,
        )]);
        let parser = Parser::new(&custom, &page_info, &settings);
        assert!(wikidot_scored_alias_open_joins_previous_line(&parser).is_none());

        let legacy = crate::settings::WikitextSettings::from_mode(
            crate::settings::WikitextMode::Page,
            crate::layout::Layout::Wikidot,
        );
        let tokenization = crate::tokenize("[[a_");
        let custom = tokenization.with_tokens(vec![crate::parsing::ExtractedToken::new(
            Token::LeftBlock,
            "[[a_",
            0..4,
        )]);
        let parser = Parser::new(&custom, &page_info, &legacy);
        assert!(wikidot_scored_alias_open_in_run(&parser, true).is_none());

        let tokenization = crate::tokenize("abc");
        let custom = tokenization.with_tokens(vec![crate::parsing::ExtractedToken::new(
            Token::Other,
            "",
            0..0,
        )]);
        let parser = Parser::new(&custom, &page_info, &legacy);
        assert!(wikidot_scored_close_joins_late_line(&parser).is_none());
    }

    #[test]
    fn crossed_numbered_quote_marks_repair_and_recurses_into_inner_quote() {
        let crossed_quote = || {
            container(
                ContainerType::Blockquote,
                vec![native_list(
                    ListType::Numbered,
                    vec![list_item(vec![scored_open(), anchor_close()])],
                )],
            )
        };
        let mut elements = vec![text!("lead"), crossed_quote()];
        mark_wikidot_quote_list_repairs(&mut elements, false);
        assert!(matches!(
            &elements[1],
            Element::Container(container)
                if container
                    .attributes()
                    .get()
                    .contains_key(WIKIDOT_QUOTE_LIST_REPAIR_MARKER)
        ));

        let nested = container(ContainerType::Blockquote, vec![crossed_quote()]);
        assert!(wikidot_crossed_numbered_quote(&nested));
    }

    #[test]
    fn table_scored_inline_swallow_hoists_top_level_anchor_tail() {
        let mut elements = vec![
            table_with_anchor(crate::tree::TableType::Simple),
            Element::Anchor {
                elements: Box::new(vec![text!("a"), Element::LineBreak, text!("tail")]),
                attributes: AttributeMap::new(),
                target: None,
            },
        ];
        let hoisted = lower_wikidot_table_scored_inline_swallow(&mut elements, false);
        assert!(hoisted.is_empty());
        assert!(
            elements
                .iter()
                .any(|e| matches!(e, Element::Text(t) if t == "tail"))
        );
    }

    #[test]
    fn blockquote_joins_note_follower_block_and_table_without_linebreak() {
        let mut elements = vec![
            container(
                ContainerType::Note,
                vec![scored_open(), text!("inner"), anchor_close()],
            ),
            Element::HorizontalRule,
        ];
        lower_wikidot_blockquote_scored_anchor_joins(&mut elements, true);
        assert!(matches!(
            &elements[0],
            Element::Container(p) if p.ctype() == ContainerType::Paragraph
        ));

        let mut elements = vec![
            text!("pre"),
            scored_open(),
            text!("x"),
            anchor_close(),
            table_with_anchor(crate::tree::TableType::Advanced),
        ];
        lower_wikidot_blockquote_scored_anchor_joins(&mut elements, true);
        assert!(matches!(
            &elements[0],
            Element::Container(p) if p.ctype() == ContainerType::Paragraph
        ));
    }

    #[test]
    fn blockquote_joins_list_tail_with_sublist_item_is_kept() {
        let list = native_list(
            ListType::Bullet,
            vec![
                ListItem::SubList {
                    element: Box::new(text!("sub")),
                },
                list_item(vec![text!("a")]),
            ],
        );
        let mut elements = vec![scored_open(), anchor_close(), list];
        lower_wikidot_blockquote_scored_anchor_joins(&mut elements, true);
        assert!(
            elements
                .iter()
                .any(|e| matches!(e, Element::Text(t) if t == "* "))
        );

        let mut elements = vec![
            native_list(
                ListType::Bullet,
                vec![ListItem::SubList {
                    element: Box::new(text!("sub")),
                }],
            ),
            scored_open(),
            text!("x"),
            anchor_close(),
        ];
        lower_wikidot_blockquote_scored_anchor_joins(&mut elements, true);
        assert_eq!(elements.len(), 4);
        assert!(matches!(
            elements[1],
            Element::Partial(PartialElement::InlineAnchorOpen(_, _))
        ));
    }

    #[test]
    fn table_scored_inline_swallow_handles_linebreak_and_nested_tail() {
        let mut elements = vec![
            table_with_anchor(crate::tree::TableType::Simple),
            Element::LineBreak,
            Element::Anchor {
                elements: Box::new(vec![text!("a"), Element::LineBreak, text!("tail")]),
                attributes: AttributeMap::new(),
                target: None,
            },
        ];
        let hoisted = lower_wikidot_table_scored_inline_swallow(&mut elements, false);
        assert!(hoisted.is_empty());
        assert!(
            elements
                .iter()
                .any(|e| matches!(e, Element::Text(t) if t == "tail"))
        );

        let inner = vec![
            table_with_anchor(crate::tree::TableType::Simple),
            scored_open(),
            anchor_close(),
            container(ContainerType::Blockquote, vec![text!("bq")]),
        ];
        let mut elements = vec![container(ContainerType::Blockquote, inner)];
        let hoisted = lower_wikidot_table_scored_inline_swallow(&mut elements, false);
        assert!(hoisted.is_empty());
        assert!(matches!(
            &elements[0],
            Element::Container(bq)
                if bq.elements().iter().any(|e| matches!(e, Element::Text(t) if t == "bq"))
        ));
    }

    #[test]
    fn deflist_div_breaks_keep_tail_without_following_paragraph() {
        let mut attrs = AttributeMap::new();
        attrs.insert_raw(cow!(crate::tree::WIKIDOT_SCORED_DIV_MARKER), cow!(""));
        let scored_div = Element::Container(Box::new(Container::new(
            ContainerType::Div,
            vec![text!("a"), Element::LineBreak, text!("b")],
            attrs,
        )));
        let mut elements = vec![Element::DefinitionList(vec![deflist_item(
            "k",
            vec![scored_div],
        )])];
        lower_wikidot_deflist_div_breaks(&mut elements);
        assert!(elements.len() >= 2);

        let unscored_div = Element::Container(Box::new(Container::new(
            ContainerType::Div,
            vec![paragraph(vec![text!("p")])],
            AttributeMap::new(),
        )));
        let mut elements = vec![Element::DefinitionList(vec![deflist_item(
            "k",
            vec![unscored_div],
        )])];
        lower_wikidot_deflist_div_breaks(&mut elements);
        assert!(elements.len() >= 2);
    }

    #[test]
    fn unscored_outer_bq_inner_scored_tolerates_noncontainer_pair_head() {
        let mut pair = vec![
            Element::LineBreak,
            container(
                ContainerType::Blockquote,
                vec![
                    paragraph(vec![scored_open(), text!("x"), anchor_close()]),
                    container(
                        ContainerType::Blockquote,
                        vec![paragraph(vec![text!("x3"), anchor_close()])],
                    ),
                ],
            ),
        ];
        assert!(lower_wikidot_unscored_outer_bq_inner_scored(
            &mut pair,
            &AttributeMap::new(),
            None,
        ));

        let mut pair = vec![
            Element::LineBreak,
            container(
                ContainerType::Blockquote,
                vec![paragraph(vec![
                    scored_open(),
                    text!("x"),
                    anchor_close(),
                    text!("cont"),
                    anchor_close(),
                ])],
            ),
        ];
        assert!(lower_wikidot_unscored_outer_bq_inner_scored(
            &mut pair,
            &AttributeMap::new(),
            None,
        ));
    }
}

#[cfg(test)]
mod coverage_batch5_scored_anchor_tests {
    use super::*;

    fn paragraph(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            elements,
            AttributeMap::new(),
        )))
    }

    fn anchor_close() -> Element<'static> {
        Element::Partial(PartialElement::InlineAnchorClose(Box::new(cow!(
            "\u{5b}\u{5b}/a]]"
        ))))
    }

    fn scored_open() -> Element<'static> {
        let mut attrs = AttributeMap::new();
        attrs.insert_raw(
            cow!(crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE),
            cow!(""),
        );
        Element::Partial(PartialElement::InlineAnchorOpen(attrs, None))
    }

    #[test]
    fn note_collapse_keeps_following_block_element() {
        let note = Element::Container(Box::new(Container::new(
            ContainerType::Note,
            vec![scored_open(), text!("inner"), anchor_close()],
            AttributeMap::new(),
        )));
        let table = Element::Table(Box::new(crate::tree::Table {
            table_type: crate::tree::TableType::Simple,
            attributes: AttributeMap::new(),
            rows: Vec::new(),
        }));
        let mut elements = vec![note, table];
        lower_wikidot_blockquote_scored_anchor_joins(&mut elements, true);
        assert!(
            matches!(elements.first(), Some(Element::Container(c)) if c.ctype() == ContainerType::Paragraph)
        );
    }

    #[test]
    fn table_anchor_tail_fix_without_paragraph_outer_keeps_anchor() {
        let table = Element::Table(Box::new(crate::tree::Table {
            table_type: crate::tree::TableType::Advanced,
            attributes: AttributeMap::new(),
            rows: Vec::new(),
        }));
        let mut elements = vec![
            Element::Partial(PartialElement::InlineAnchorOpen(AttributeMap::new(), None)),
            table,
            Element::Partial(PartialElement::InlineAnchorOpen(AttributeMap::new(), None)),
            text!("x"),
            Element::LineBreak,
            Element::DefinitionList(Vec::new()),
        ];
        let open = elements.remove(0);
        elements.insert(0, paragraph(vec![open]));
        lower_wikidot_anchor_table_and_tail_fixes(&mut elements);
        assert!(matches!(
            elements.first(),
            Some(Element::Container(c))
                if matches!(c.elements(), [Element::Anchor { .. }])
        ));

        let table = Element::Table(Box::new(crate::tree::Table {
            table_type: crate::tree::TableType::Advanced,
            attributes: AttributeMap::new(),
            rows: vec![crate::tree::TableRow {
                attributes: AttributeMap::new(),
                cells: vec![crate::tree::TableCell {
                    header: false,
                    column_span: std::num::NonZeroU32::new(1).unwrap(),
                    align: None,
                    attributes: AttributeMap::new(),
                    elements: vec![Element::Anchor {
                        elements: Box::new(Vec::new()),
                        attributes: AttributeMap::new(),
                        target: None,
                    }],
                }],
            }],
        }));
        let mut elements = vec![
            Element::Partial(PartialElement::InlineAnchorOpen(AttributeMap::new(), None)),
            table,
            Element::Partial(PartialElement::InlineAnchorOpen(AttributeMap::new(), None)),
            text!("x"),
            Element::LineBreak,
            Element::DefinitionList(Vec::new()),
        ];
        lower_wikidot_anchor_table_and_tail_fixes(&mut elements);
        assert!(matches!(elements.first(), Some(Element::Anchor { .. })));
    }

    #[test]
    fn blockquote_scored_anchor_list_merges_paragraph_without_following_list() {
        let mut attrs = AttributeMap::new();
        attrs.insert(
            crate::parsing::inline_scope::WIKIDOT_SCORE_ANCHOR_ATTRIBUTE,
            cow!("1"),
        );
        let list = Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![
                    Element::Partial(PartialElement::InlineAnchorOpen(attrs, None)),
                    text!("a"),
                    Element::Partial(PartialElement::InlineAnchorClose(Box::new(cow!(
                        ""
                    )))),
                ]),
                attributes: AttributeMap::new(),
            }]),
            wikidot_explicit_block: false,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        };
        let mut elements = vec![list, paragraph(vec![text!("tail")]), text!("after")];
        lower_wikidot_blockquote_scored_anchor_joins(&mut elements, true);
        assert_eq!(elements.len(), 2);
    }
}
