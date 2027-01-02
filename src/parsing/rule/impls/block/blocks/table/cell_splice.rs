/*
 * parsing/rule/impls/block/blocks/table/cell_splice.rs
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

pub(super) fn cross_li_wrap_outer<'t>(
    outer: Option<Element<'t>>,
    inner: Element<'t>,
) -> Vec<Element<'t>> {
    let Some(Element::List {
        ltype,
        mut items,
        attributes,
        wikidot_explicit_block,
        wikidot_marker_head_spawn,
        wikidot_unclosed,
    }) = outer
    else {
        return vec![inner];
    };
    let mut slot: Option<(&mut Vec<Element<'t>>, Option<usize>)> = None;
    for item in items.iter_mut() {
        let crate::tree::ListItem::Elements { elements, .. } = item else {
            continue;
        };
        let position = elements
            .iter()
            .rposition(|element| matches!(element, Element::List { .. }));
        slot = Some((elements, position));
    }
    let Some((elements, position)) = slot else {
        return vec![inner];
    };
    if let Some(position) = position {
        elements[position] = inner;
    } else {
        elements.push(inner);
    }
    vec![Element::List {
        ltype,
        items,
        attributes,
        wikidot_explicit_block,
        wikidot_marker_head_spawn,
        wikidot_unclosed,
    }]
}

/// Pop one trailing break from the spliced li's last content item
/// path: the break terminating the spliced li's own last line belongs
/// to the splice (live eats it in every li-yield-tail splice shape).
pub(super) fn trim_spliced_li_close_break(elements: &mut Vec<Element<'_>>) {
    match elements.last_mut() {
        Some(Element::LineBreak) => {
            elements.pop();
        }
        Some(Element::List { items, .. }) => trim_spliced_li_close_break_items(items),
        _ => {}
    }
}

pub(super) fn trim_spliced_li_close_break_items(items: &mut [crate::tree::ListItem<'_>]) {
    match items.last_mut() {
        Some(crate::tree::ListItem::Elements { elements, .. }) => {
            trim_spliced_li_close_break(elements)
        }
        Some(crate::tree::ListItem::SubList { element }) => {
            if let Element::List { items, .. } = &mut **element {
                trim_spliced_li_close_break_items(items);
            }
        }
        _ => {}
    }
}

pub(super) fn flatten_list_item<'t>(item: crate::tree::ListItem<'t>) -> Vec<Element<'t>> {
    match item {
        crate::tree::ListItem::Elements { elements, .. } => *elements,
        crate::tree::ListItem::SubList { element } => vec![*element],
    }
}

/// Whether the list carries splice-residue close tokens (`[[row]]` etc.),
/// i.e. whether it is a spliced-items list whose contents were cut (the
/// flatten-and-foster shapes, e.g. bold-control's `* * [[/row]]` items)
/// rather than a fresh tail list block (a list line issued after the
/// splice point, e.g. splice-bare-close-list's `* **` line, which live
/// keeps as a real `<ul>`).
fn list_items_carry_splice_tokens(items: &[crate::tree::ListItem<'_>]) -> bool {
    items.iter().any(|item| match item {
        crate::tree::ListItem::Elements { elements, .. } => elements
            .iter()
            .any(|e| matches!(e, Element::Text(text) if text.contains("[["))),
        crate::tree::ListItem::SubList { element } => list_carries_splice_tokens(element),
    })
}

pub(super) fn list_carries_splice_tokens(element: &Element<'_>) -> bool {
    match element {
        Element::List { items, .. } => list_items_carry_splice_tokens(items),
        _ => false,
    }
}

fn take_container_if<'t>(
    elements: &mut Vec<Element<'t>>,
    index: usize,
    pred: impl FnOnce(&Container<'t>) -> bool,
) -> Option<Box<Container<'t>>> {
    let mut slot = Element::LineBreak;
    std::mem::swap(&mut slot, &mut elements[index]);
    match slot {
        Element::Container(container) if pred(&container) => {
            elements.remove(index);
            Some(container)
        }
        other => {
            elements[index] = other;
            None
        }
    }
}

fn take_text_if<'t>(
    elements: &mut Vec<Element<'t>>,
    index: usize,
    pred: impl FnOnce(&str) -> bool,
) -> Option<Cow<'t, str>> {
    let mut slot = Element::LineBreak;
    std::mem::swap(&mut slot, &mut elements[index]);
    match slot {
        Element::Text(text) if pred(&text) => {
            elements.remove(index);
            Some(text)
        }
        other => {
            elements[index] = other;
            None
        }
    }
}

struct DivHeadListSplit<'t> {
    before: Vec<crate::tree::ListItem<'t>>,
    elements: Vec<Element<'t>>,
    open_at: usize,
    rest: Vec<crate::tree::ListItem<'t>>,
}

fn split_div_head_list_item<'t>(
    items: Vec<crate::tree::ListItem<'t>>,
) -> Result<DivHeadListSplit<'t>, Vec<crate::tree::ListItem<'t>>> {
    let mut before = Vec::new();
    let mut iter = items.into_iter();
    while let Some(item) = iter.next() {
        match item {
            crate::tree::ListItem::Elements { elements, .. }
                if let Some(open_at) = elements.iter().position(|e| {
                    matches!(e, Element::Partial(PartialElement::WikidotBlockOpen(_)))
                }) =>
            {
                return Ok(DivHeadListSplit {
                    before,
                    elements: *elements,
                    open_at,
                    rest: iter.collect(),
                });
            }
            other => before.push(other),
        }
    }
    Err(before)
}

fn straddle_holds_div_closer(tail: &[Element<'_>]) -> bool {
    let text: String = tail.iter().filter_map(straddle_tail_text).collect();
    find_ignore_ascii_case(&text, "[[/div]]").is_some()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn extract_table_cells<'r, 't>(
    parser: &Parser<'r, 't>,
    elements: Vec<Element<'t>>,
    mut straddle_list_pending: bool,
    mut li_tail_transfer: Option<Element<'t>>,
    li_yield_tail: bool,
    cross_li_eject: Vec<Element<'t>>,
    mut cross_li_outer: Option<Element<'t>>,
    cell_spans: &[(usize, usize)],
    row_source_end: usize,
) -> Result<ExtractedTableCells<'t>, ParseError> {
    let legacy = parser.settings().layout.legacy();
    let mut cells = Vec::new();
    let mut residuals = Vec::new();
    let mut foster = Vec::new();
    let mut straddle_tail: Vec<Element<'t>> = Vec::new();
    let mut pending_break = false;
    let splice_active = li_yield_tail || straddle_list_pending;
    // A `[[div]]` that opens on a spliced list line is a real block on
    // live: the head's list markers are the splice's residue, not
    // nested-item context. It still parses flat (the source line has
    // `*` markers), but the frame builder pairs opens and closes
    // only within one region. Gather the open, the remaining spliced
    // lines, and the matching close into one foster region so the
    // pair forms a `<div>` around the list (live divafter).
    let mut open_div: Option<(Vec<Element<'t>>, usize)> = None;
    let mut absorb_item_close_breaks = false;
    let mut yield_foster_len = 0usize;
    let mut after_seam = false;
    for eject in cross_li_eject {
        foster.push(Element::Partial(PartialElement::WikidotFoster(Box::new(
            vec![eject],
        ))));
    }
    if !foster.is_empty() {
        yield_foster_len = foster.len();
    }

    for element in elements {
        let was_seam = after_seam;
        after_seam = false;
        match element {
            Element::Partial(PartialElement::TableCell(cell)) if residuals.is_empty() => {
                if !straddle_tail.is_empty() {
                    if !legacy || cells.is_empty() || straddle_opens_cell(&straddle_tail)
                    {
                        return Err(
                            parser.make_err(ParseErrorKind::TableRowContainsNonCell)
                        );
                    }
                    trim_inter_row_gap(&mut straddle_tail);
                    foster.extend((!straddle_tail.is_empty()).then(|| {
                        let gap_source = if cells.len() < cell_spans.len() {
                            let start = cell_spans
                                .get(cells.len().saturating_sub(1))
                                .map(|span| span.1);
                            let end = cell_spans.get(cells.len()).map(|span| span.0);
                            start.zip(end).and_then(|(start, end)| {
                                parser.full_text().inner().get(start..end)
                            })
                        } else {
                            None
                        };
                        let mut fostered = std::mem::take(&mut straddle_tail);
                        collapse_wikidot_tableadv_blank_lines(&mut fostered, gap_source);
                        fostered.push(Element::Text(Cow::Borrowed("\n")));
                        Element::Partial(PartialElement::WikidotFoster(Box::new(
                            fostered,
                        )))
                    }));
                }
                cells.push(cell);
                absorb_item_close_breaks = false;
            }

            Element::List {
                ltype,
                items,
                attributes,
                wikidot_explicit_block,
                wikidot_marker_head_spawn,
                wikidot_unclosed,
            } if !cells.is_empty() => {
                if let Some((region, _)) = &mut open_div {
                    // Inside a spliced tail's div the following lines
                    // stay one nested list: live opens the div and
                    // parses its body as block content.
                    region.push(Element::List {
                        ltype,
                        items,
                        attributes,
                        wikidot_explicit_block,
                        wikidot_marker_head_spawn,
                        wikidot_unclosed,
                    });
                } else if let Some(transfer) = li_tail_transfer.take() {
                    match transfer {
                        Element::List {
                            ltype: head_type,
                            items: mut head_items,
                            ..
                        } if head_type == ltype => {
                            for item in head_items.iter_mut() {
                                if let crate::tree::ListItem::Elements {
                                    elements, ..
                                } = item
                                {
                                    crate::delayed::trim_trailing_ascii_space(elements);
                                }
                            }
                            head_items.extend(*items);
                            let merged = Element::List {
                                ltype,
                                attributes,
                                items: head_items,
                                wikidot_explicit_block,
                                wikidot_marker_head_spawn,
                                wikidot_unclosed,
                            };
                            let fostered =
                                cross_li_wrap_outer(cross_li_outer.take(), merged);
                            foster.push(Element::Partial(PartialElement::WikidotFoster(
                                Box::new(fostered),
                            )));
                        }
                        transfer => {
                            let element = Element::List {
                                ltype,
                                items,
                                attributes,
                                wikidot_explicit_block,
                                wikidot_marker_head_spawn,
                                wikidot_unclosed,
                            };
                            let wrapped =
                                cross_li_wrap_outer(cross_li_outer.take(), transfer);
                            foster.push(Element::Partial(PartialElement::WikidotFoster(
                                Box::new(wrapped),
                            )));
                            foster.push(Element::Partial(PartialElement::WikidotFoster(
                                Box::new(vec![element]),
                            )));
                        }
                    }
                    yield_foster_len = foster.len();
                } else if straddle_list_pending || li_yield_tail {
                    straddle_list_pending = false;
                    if !list_items_carry_splice_tokens(&items) {
                        // A fresh tail list block (a list line issued
                        // after the splice point, no cut tokens inside,
                        // e.g. splice-bare-close-list's `* **` line):
                        // live keeps it as a real `<ul>` in the foster
                        // and never pairs the marker inside it.
                        foster.push(Element::Partial(PartialElement::WikidotFoster(
                            Box::new(vec![Element::List {
                                ltype,
                                items,
                                attributes,
                                wikidot_explicit_block,
                                wikidot_marker_head_spawn,
                                wikidot_unclosed,
                            }]),
                        )));
                        if li_yield_tail {
                            yield_foster_len = foster.len();
                        }
                    } else {
                        let mut bare = Vec::new();
                        match split_div_head_list_item(*items) {
                            Ok(DivHeadListSplit {
                                before,
                                mut elements,
                                open_at,
                                rest,
                            }) => {
                                bare.extend(before.into_iter().flat_map(|item| {
                                    flatten_list_item(item).into_iter()
                                }));
                                bare.extend(elements.drain(..open_at));
                                let mut region = vec![elements.remove(0)];
                                region.extend(elements);
                                for item in rest {
                                    region.extend(flatten_list_item(item));
                                }
                                foster.push(Element::Partial(
                                    PartialElement::WikidotFoster(Box::new(bare)),
                                ));
                                open_div = Some((region, 1));
                            }
                            Err(items) => {
                                for item in items.into_iter() {
                                    bare.extend(flatten_list_item(item));
                                }
                                foster.push(Element::Partial(
                                    PartialElement::WikidotFoster(Box::new(bare)),
                                ));
                            }
                        }
                        if li_yield_tail {
                            yield_foster_len = foster.len();
                        }
                    }
                } else {
                    foster.push(Element::Partial(PartialElement::WikidotFoster(
                        Box::new(vec![Element::List {
                            ltype,
                            items,
                            attributes,
                            wikidot_explicit_block,
                            wikidot_marker_head_spawn,
                            wikidot_unclosed,
                        }]),
                    )));
                }
            }

            Element::Partial(PartialElement::WikidotFoster(_)) => {
                foster.push(element);
                if li_yield_tail {
                    absorb_item_close_breaks = true;
                    pending_break = false;
                }
            }

            Element::Partial(
                PartialElement::WikidotBlockOpen(_)
                | PartialElement::WikidotBlockClose(_),
            ) => {
                if !straddle_tail.is_empty() {
                    let tail = std::mem::take(&mut straddle_tail);
                    foster.push(Element::Partial(PartialElement::WikidotFoster(
                        Box::new(tail),
                    )));
                }
                if matches!(
                    element,
                    Element::Partial(PartialElement::WikidotBlockOpen(_))
                ) {
                    if let Some((region, depth)) = &mut open_div {
                        *depth += 1;
                        region.push(element);
                    } else {
                        foster.push(Element::Partial(PartialElement::WikidotFoster(
                            Box::new(vec![element]),
                        )));
                    }
                } else if let Some((region, depth)) = &mut open_div {
                    *depth -= 1;
                    region.push(element);
                    if *depth == 0 {
                        let (finished, _) = open_div.take().expect("open div region");
                        foster.push(Element::Partial(PartialElement::WikidotFoster(
                            Box::new(finished),
                        )));
                        // Live puts one line break after the div and
                        // before the `[[cell]]` residual (`</div><br/>`).
                        foster.push(Element::Partial(PartialElement::WikidotFoster(
                            Box::new(vec![Element::LineBreak]),
                        )));
                        absorb_item_close_breaks |= li_yield_tail;
                        pending_break &= !li_yield_tail;
                        yield_foster_len =
                            [yield_foster_len, foster.len()][usize::from(li_yield_tail)];
                    }
                } else {
                    foster.push(Element::Partial(PartialElement::WikidotFoster(
                        Box::new(vec![element]),
                    )));
                }
            }

            Element::Text(text)
                if !cells.is_empty() && is_cell_closer_residual(&text) =>
            {
                if pending_break && !foster.is_empty() && foster.len() != yield_foster_len
                {
                    foster.push(Element::LineBreak);
                }
                pending_break = false;
                let closer_exact =
                    is_cell_closer(text.trim_end_matches([' ', '\t', '\n', '\r']));
                let same_line_prefix = !straddle_tail.is_empty()
                    && !straddle_tail
                        .iter()
                        .any(|el| matches!(el, Element::LineBreak));
                let hoists_tail = legacy
                    && !splice_active
                    && residuals.is_empty()
                    && !straddle_tail.is_empty()
                    && !(same_line_prefix
                        && straddle_tail
                            .iter()
                            .all(|element| matches!(element, Element::Text(_))))
                    && !straddle_holds_div_closer(&straddle_tail);
                if closer_exact && same_line_prefix && !hoists_tail {
                    // Split "text before closer" residual (item 87): the prefix
                    // accumulated in straddle_tail, the closer arrived as a
                    // separate element. Merge into one residual line.
                    let mut prefix = String::new();
                    for el in straddle_tail.drain(..) {
                        if let Some(t) = straddle_tail_text(&el) {
                            prefix.push_str(&t);
                        }
                    }
                    residuals
                        .push(std::borrow::Cow::Owned(format!("{}{}", prefix, text)));
                } else if hoists_tail
                    || legacy
                        && !splice_active
                        && straddle_opens_scored_cell(&straddle_tail)
                {
                    let mut hoisted = std::mem::take(&mut straddle_tail);
                    hoisted.push(Element::Text(text));
                    trim_inter_row_gap(&mut hoisted);
                    let gap_source = if cells.len() < cell_spans.len() {
                        let start = cell_spans
                            .get(cells.len().saturating_sub(1))
                            .map(|span| span.1);
                        let end = cell_spans.get(cells.len()).map(|span| span.0);
                        start.zip(end).and_then(|(start, end)| {
                            parser.full_text().inner().get(start..end)
                        })
                    } else {
                        cell_spans.get(cells.len().saturating_sub(1)).and_then(
                            |&(_, start)| {
                                parser.full_text().inner().get(start..row_source_end).map(
                                    |slice| {
                                        strip_trailing_block_closer(slice, "[[/row]]")
                                    },
                                )
                            },
                        )
                    };
                    collapse_wikidot_tableadv_blank_lines(&mut hoisted, gap_source);
                    hoisted.push(Element::Text(Cow::Borrowed("\n")));
                    foster.push(Element::Partial(PartialElement::WikidotFoster(
                        Box::new(hoisted),
                    )));
                } else {
                    residuals.push(text);
                }
            }

            Element::Text(ref text) if !cells.is_empty() && !text.trim().is_empty() => {
                straddle_tail.push(element);
            }

            Element::LineBreak if !straddle_tail.is_empty() => {
                straddle_tail.push(element);
            }

            Element::LineBreak if !cells.is_empty() && !foster.is_empty() => {
                if !absorb_item_close_breaks {
                    pending_break = true;
                }
            }

            Element::LineBreak if was_seam => {
                after_seam = true;
            }

            Element::Container(ref container)
                if !cells.is_empty()
                    && container.ctype() == crate::tree::ContainerType::Paragraph =>
            {
                straddle_tail.push(element);
            }

            Element::Delayed(delayed) if delayed.is_suppression_seam() => {
                after_seam = true;
            }

            element if element.is_whitespace() => {
                if !cells.is_empty()
                    && !straddle_tail.is_empty()
                    && matches!(element, Element::Text(_))
                {
                    straddle_tail.push(element);
                }
            }

            element
                if legacy
                    && !cells.is_empty()
                    && !matches!(element, Element::Partial(_)) =>
            {
                straddle_tail.push(element);
            }

            _element => {
                return Err(parser.make_err(ParseErrorKind::TableRowContainsNonCell));
            }
        }
    }
    if let Some(transfer) = li_tail_transfer.take() {
        let wrapped = cross_li_wrap_outer(cross_li_outer.take(), transfer);
        foster.push(Element::Partial(PartialElement::WikidotFoster(Box::new(
            wrapped,
        ))));
    }
    if let Some((unclosed, _)) = open_div.take() {
        foster.push(Element::Partial(PartialElement::WikidotFoster(Box::new(
            unclosed,
        ))));
    }
    if !straddle_tail.is_empty() {
        let preceding_source = if legacy {
            cell_spans
                .first()
                .zip(cell_spans.last())
                .and_then(|(first, last)| parser.full_text().inner().get(first.0..last.1))
                .or(Some(""))
        } else {
            None
        };
        match rescue_straddle_tail(straddle_tail, preceding_source) {
            Ok(fostered) => {
                if !fostered.is_empty() {
                    foster.push(Element::Partial(PartialElement::WikidotFoster(
                        Box::new(fostered),
                    )));
                }
            }
            Err(tail) if splice_active => {
                // A splice is active in this row, so the tail is the
                // splice's residue: live fosters it as-is (a bare
                // closer like `**` is the fostered tail's inline
                // closer, so it must survive to the marker pass)
                // instead of rejecting the whole row. Its item-close
                // line breaks are structural (each closers line's
                // newline belongs to its structural closer): live
                // keeps only one line break after the tail's last
                // content line (`**` line, `y` line, one `<br/>` sum).
                let mut collapsed: Vec<Element<'t>> = Vec::with_capacity(tail.len());
                for element in tail {
                    if matches!(element, Element::LineBreak)
                        && matches!(collapsed.last(), Some(Element::LineBreak))
                    {
                        continue;
                    }
                    collapsed.push(element);
                }
                foster.push(Element::Partial(PartialElement::WikidotFoster(Box::new(
                    collapsed,
                ))));
            }
            Err(_)
                if legacy
                    && parser.in_wikidot_advanced_table_cell_body()
                    && !cells.is_empty() =>
            {
                let gap_source = cell_spans.last().and_then(|&(_, start)| {
                    parser
                        .full_text()
                        .inner()
                        .get(start..row_source_end)
                        .map(|slice| strip_trailing_block_closer(slice, "[[/row]]"))
                });
                if let Some(fostered) =
                    gap_source.and_then(build_nested_midtext_stray_closer_foster)
                {
                    residuals.clear();
                    foster.push(Element::Partial(PartialElement::WikidotFoster(
                        Box::new(fostered),
                    )));
                } else {
                    return Err(parser.make_err(ParseErrorKind::TableRowContainsNonCell));
                }
            }
            Err(_) => {
                return Err(parser.make_err(ParseErrorKind::TableRowContainsNonCell));
            }
        }
    }

    if li_yield_tail {
        // The spliced li's last content line's own terminator belongs
        // to the splice, not to the value inside the cell: live eats
        // it (splicenolist `<li><strong>x</strong></li>`, splice-bare-
        // close-list `<li>**x<br>` → `<li>**x</li>`, splice-bare-tail-y
        // `<li>x</li>`).
        if let Some(cell) = cells.last_mut() {
            trim_spliced_li_close_break(&mut cell.elements);
        }
    }

    if legacy && parser.in_wikidot_advanced_table_cell_body() && residuals.len() >= 2 {
        let gap_source = cell_spans.last().and_then(|&(_, start)| {
            parser
                .full_text()
                .inner()
                .get(start..row_source_end)
                .map(|slice| strip_trailing_block_closer(slice, "[[/row]]"))
        });
        if gap_source.is_some_and(first_stray_cell_closer_followed_by_blank_line) {
            residuals[1] = Cow::Owned(format!("\n{}", residuals[1]));
        }
    }

    Ok((cells.into_iter().map(|c| *c).collect(), residuals, foster))
}

pub(super) fn split_wikidot_foster<'t>(
    parser: &Parser<'_, '_>,
    elements: Vec<Element<'t>>,
) -> (Vec<Element<'t>>, Vec<Element<'t>>, bool) {
    if !parser.settings().layout.legacy() {
        return (elements, Vec::new(), false);
    }
    let split = elements.iter().position(|element| {
        matches!(
            element,
            Element::Partial(PartialElement::WikidotBlockClose(kind))
                if parser.wikidot_close_is_foster(kind.head_byte())
        )
    });
    let (mut cell, mut foster, mut had) = match split {
        Some(index) => {
            let mut cell = elements;
            let mut foster = cell.split_off(index);
            foster.remove(0);
            let pre = partition_wikidot_foster(foster);
            (cell, pre, true)
        }
        None => (elements, Vec::new(), false),
    };
    if lift_ready_foster(&mut cell, &mut foster) {
        had = true;
    }
    (cell, foster, had)
}

pub(super) fn lift_ready_foster<'t>(
    cell: &mut Vec<Element<'t>>,
    foster: &mut Vec<Element<'t>>,
) -> bool {
    let mut lifted = false;
    let mut index = 0;
    while index < cell.len() {
        let is_foster = matches!(
            cell[index],
            Element::Partial(PartialElement::WikidotFoster(_))
        );
        if is_foster && !followed_by_table(cell, index) {
            foster.push(cell.remove(index));
            lifted = true;
        } else {
            index += 1;
        }
    }
    lifted
}

pub(super) fn followed_by_table(cell: &[Element<'_>], index: usize) -> bool {
    cell[index + 1..]
        .iter()
        .find(|element| !element.is_whitespace())
        .is_some_and(|element| matches!(element, Element::Table(_)))
}

pub(super) fn partition_wikidot_foster<'t>(tail: Vec<Element<'t>>) -> Vec<Element<'t>> {
    let mut pre = Vec::new();
    let mut run = Vec::new();
    for element in tail {
        let hoisted = matches!(
            element,
            Element::Partial(ref partial) if partial.is_wikidot_block_control()
        );
        if hoisted {
            push_foster_run(&mut run, &mut pre);
            pre.push(element);
        } else {
            run.push(element);
        }
    }
    push_foster_run(&mut run, &mut pre);
    pre
}

pub(super) fn push_foster_run<'t>(
    run: &mut Vec<Element<'t>>,
    pre: &mut Vec<Element<'t>>,
) {
    if run.iter().all(|element| element.is_whitespace()) {
        run.clear();
    } else {
        pre.push(Element::Partial(PartialElement::WikidotFoster(Box::new(
            std::mem::take(run),
        ))));
    }
}

pub(super) fn is_cell_closer(source: &str) -> bool {
    source.eq_ignore_ascii_case("[[/cell]]") || source.eq_ignore_ascii_case("[[/hcell]]")
}

/// True when `source` is a stray cell/hcell closer residual: either the exact
/// closer token, or text before the closer on the same line with no text after
/// it (item 87). Live keeps the whole residual line and a following newline
/// before the table; text after the closer makes the construction invalid.
pub(super) fn is_cell_closer_residual(source: &str) -> bool {
    if is_cell_closer(source) {
        return true;
    }
    let content = source.trim_end_matches([' ', '\t', '\n', '\r']);
    let Some((pos, len)) = last_cell_closer(content) else {
        return false;
    };
    pos + len == content.len()
}

pub(super) fn last_cell_closer(haystack: &str) -> Option<(usize, usize)> {
    let lower = haystack.to_ascii_lowercase();
    let mut best: Option<(usize, usize)> = None;
    for needle in ["[[/cell]]", "[[/hcell]]"] {
        if let Some(pos) = lower.rfind(needle)
            && best.is_none_or(|(b, _)| pos > b)
        {
            best = Some((pos, needle.len()));
        }
    }
    best
}

pub(super) fn normalize_wikidot_cell_lead_before_scored_list<'t>(
    elements: &mut Vec<Element<'t>>,
    body_source: &str,
) {
    let body_source = if let Some(rest) = body_source
        .strip_prefix("\r\n")
        .or_else(|| body_source.strip_prefix('\n'))
    {
        if has_literal_table_opener(rest.lines().next().unwrap_or("")) {
            rest
        } else {
            return;
        }
    } else {
        body_source
    };
    let Some(nl_pos) = body_source.find('\n') else {
        return;
    };
    let first_line = body_source[..nl_pos].trim_end_matches('\r');
    if first_line.is_empty() || first_line == "--" {
        return;
    }
    let after_first = body_source[nl_pos + 1..].trim_start_matches([' ', '\t']);
    let lower = after_first.to_ascii_lowercase();
    if !(lower.starts_with("[[ul_") || lower.starts_with("[[ol_"))
        || !lower.get(5..).is_some_and(|tail| {
            tail.starts_with("]]")
                || tail.as_bytes().first().is_some_and(u8::is_ascii_whitespace)
        })
    {
        return;
    }
    let Some((list_idx, list_items)) =
        elements.iter().enumerate().find_map(|(idx, el)| match el {
            Element::List { items, .. } => Some((idx, items)),
            _ => None,
        })
    else {
        return;
    };
    if list_idx == 0 {
        return;
    }
    let list_has_para = list_items.iter().any(|item| match item {
        crate::tree::ListItem::Elements { elements, .. } => elements.iter().any(|el| {
            matches!(
                el,
                Element::Container(c) if c.ctype() == ContainerType::Paragraph
            )
        }),
        _ => false,
    }) || matches!(
        elements.get(list_idx + 1),
        Some(Element::Container(c)) if c.ctype() == ContainerType::Paragraph
    );
    if list_idx == 1 {
        let mut slot = Element::LineBreak;
        std::mem::swap(&mut slot, &mut elements[0]);
        match slot {
            Element::Container(mut container)
                if container.ctype() == ContainerType::Paragraph =>
            {
                while matches!(container.elements().last(), Some(Element::LineBreak)) {
                    container.elements_mut().pop();
                }
                if !list_has_para {
                    elements.remove(0);
                    let lead: Vec<Element<'t>> = (*container).into();
                    elements.splice(0..0, lead);
                } else {
                    elements[0] = Element::Container(container);
                }
                return;
            }
            other => {
                elements[0] = other;
            }
        }
    }
    let mut lead: Vec<Element<'t>> = elements.drain(..list_idx).collect();
    while matches!(lead.last(), Some(Element::LineBreak)) {
        lead.pop();
    }
    if list_has_para {
        elements.insert(
            0,
            Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                lead,
                AttributeMap::new(),
            ))),
        );
    } else {
        elements.splice(0..0, lead);
    }
}

pub(super) fn restore_nested_table_cell_seams<'t>(
    elements: &mut Vec<Element<'t>>,
    body_source: &str,
) {
    if matches!(elements.first(), Some(Element::Table(_)))
        && has_leading_nested_table_break_paragraph(body_source)
    {
        elements.insert(0, make_break_only_paragraph());
    }
    if matches!(elements.last(), Some(Element::Table(_)))
        && has_trailing_nested_table_break_paragraph(body_source)
    {
        elements.push(make_break_only_paragraph());
    }
}

pub(super) fn restore_nested_table_cell_text_seam_breaks<'t>(
    elements: &mut Vec<Element<'t>>,
    body_source: &str,
) {
    let Some(table_idx) = elements
        .iter()
        .position(|el| matches!(el, Element::Table(_)))
    else {
        return;
    };
    if table_idx > 0
        && let Some(table_pos) = find_table_opener_in_cell(body_source)
    {
        let prefix = strip_wikidot_comments(&body_source[..table_pos]);
        let segment = prefix.rsplit("\n\n").next().unwrap_or(&prefix);
        let seam_break = match segment.rfind('\n') {
            Some(nl) => {
                let after = &segment[nl + 1..];
                !after.is_empty()
                    && after.bytes().all(|b| matches!(b, b' ' | b'\t'))
                    && !segment[..nl].trim().is_empty()
            }
            None => false,
        };
        if seam_break
            && let Some(Element::Container(container)) = elements.get_mut(table_idx - 1)
            && container.ctype() == ContainerType::Paragraph
            && !matches!(container.elements().last(), Some(Element::LineBreak))
        {
            container.elements_mut().push(Element::LineBreak);
        }
    }
    if table_idx + 1 < elements.len() {
        let lower = body_source.to_ascii_lowercase();
        if let Some(close_pos) = lower.rfind("[[/table]]") {
            let suffix = &body_source[close_pos + 10..];
            let segment = suffix.split("\n\n").next().unwrap_or(suffix);
            let seam_break = match segment.find('\n') {
                Some(nl) => {
                    let before = &segment[..nl];
                    !before.is_empty()
                        && before.bytes().all(|b| matches!(b, b' ' | b'\t'))
                        && !segment[nl + 1..].trim().is_empty()
                }
                None => false,
            };
            if seam_break
                && let Some(Element::Container(container)) =
                    elements.get_mut(table_idx + 1)
                && container.ctype() == ContainerType::Paragraph
                && !matches!(container.elements().first(), Some(Element::LineBreak))
            {
                container.elements_mut().insert(0, Element::LineBreak);
            }
        }
    }
}

/// REFCORR269 (#741): when a nested failed table inside a cell ejected a
/// trailing `[[/cell]][[/row]]` / `[[/hcell]][[/row]]` residual immediately
/// after `Element::Table` and the cell continues with further content (e.g.
/// `after`), move that residual to the end of the cell after `<br />` and
/// unwrap the trailing paragraph so live Wikidot's bare-tail layout matches.
pub(super) fn lift_triple_nested_table_stray_closer<'t>(elements: &mut Vec<Element<'t>>) {
    let Some(Element::Table(mid_table)) = elements.last_mut() else {
        return;
    };
    let Some(mid_row) = mid_table.rows.last_mut() else {
        return;
    };
    let Some(mid_cell) = mid_row.cells.last_mut() else {
        return;
    };
    let len = mid_cell.elements.len();
    if len < 3 {
        return;
    }
    let has_foster_stray_table = mid_cell.elements[..len - 2].iter().any(|el| {
        matches!(
            el,
            Element::Text(text) if text.to_ascii_lowercase().contains("[[/table]]")
        )
    });
    if !has_foster_stray_table
        || !matches!(&mid_cell.elements[len - 2], Element::Table(_))
        || !matches!(
            &mid_cell.elements[len - 1],
            Element::Text(text) if is_cell_row_closer_pair(text)
        )
    {
        return;
    }
    let closer = mid_cell.elements.pop().expect("len >= 3");
    elements.push(closer);
}

pub(super) fn relocate_nested_failed_table_cell_residual<'t>(
    elements: &mut Vec<Element<'t>>,
) {
    let mut found = None;
    for idx in 0..elements.len().saturating_sub(2) {
        if matches!(&elements[idx], Element::Table(_))
            && let Some(raw) = take_text_if(elements, idx + 1, is_cell_row_closer_pair)
        {
            found = Some((idx + 1, raw));
            break;
        }
    }
    let Some((residual_pos, residual_raw)) = found else {
        return;
    };
    let residual = residual_raw
        .trim_matches(['\n', '\r', ' ', '\t'])
        .to_owned();
    let tail: Vec<Element<'t>> = elements.drain(residual_pos..).collect();
    elements.push(Element::Text(Cow::Borrowed("\n")));
    for (idx, item) in tail.into_iter().enumerate() {
        if idx > 0 {
            elements.push(Element::LineBreak);
        }
        match item {
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph =>
            {
                let children: Vec<Element<'t>> = (*container).into();
                elements.extend(children);
            }
            other => elements.push(other),
        }
    }
    // REFCORR272 (#753): do not emit a spurious <br /> before [[/cell]][[/row]]
    // when the trailing content ends with a sibling nested table.
    if matches!(elements.last(), Some(Element::Table(_))) {
        elements.push(Element::Text(Cow::Borrowed("\n")));
    } else {
        elements.push(Element::LineBreak);
    }
    for (idx, line) in residual.split('\n').enumerate() {
        if idx > 0 {
            elements.push(Element::LineBreak);
        }
        let line = line.trim_end_matches('\r');
        if !line.is_empty() {
            elements.push(Element::Text(Cow::Owned(line.to_owned())));
        }
    }
}

/// REFCORR290 (#834) + REFCORR291 (#838): when a nested `[[table]]` inside an
/// outer cell has stray `[[/cell]]`/`[[/hcell]]` closer(s) before its inner
/// `[[/row]]`, live Wikidot pairs the enclosing outer cell with the first stray
/// closer (choosing `<th>` if `[[/hcell]]`), leaves any remaining stray closers
/// foster-parented before the inner table, and keeps the outer cell's own closer
/// as trailing literal text inside the outer cell.
pub(super) fn consume_nested_table_stray_cell_closer<'t>(
    elements: &mut Vec<Element<'t>>,
    source: &str,
    outer_closer_is_header: bool,
) -> Option<(bool, String)> {
    let mut found = None;
    for idx in 0..elements.len() {
        let (head, tail) = elements.split_at_mut(idx + 1);
        if let Element::Partial(PartialElement::WikidotFoster(fostered)) = &mut head[idx]
            && tail
                .iter()
                .find(|element| !element.is_whitespace())
                .is_some_and(|element| matches!(element, Element::Table(_)))
        {
            let stray_is_header = match fostered.first() {
                Some(Element::Text(text)) => {
                    let trimmed = text.trim_matches(['\n', '\r', ' ', '\t']);
                    if !is_cell_closer(trimmed) {
                        return None;
                    }
                    trimmed.eq_ignore_ascii_case("[[/hcell]]")
                }
                _ => return None,
            };
            fostered.remove(0);
            if matches!(fostered.first(), Some(Element::LineBreak)) {
                fostered.remove(0);
            }
            found = Some((idx, stray_is_header, fostered.is_empty()));
            break;
        }
    }
    let (idx, stray_is_header, fostered_empty) = found?;
    if fostered_empty {
        elements.remove(idx);
    }
    let default_closer = if outer_closer_is_header {
        "[[/hcell]]"
    } else {
        "[[/cell]]"
    };
    let outer_closer = last_cell_closer(source)
        .and_then(|(start, end)| source.get(start..end))
        .unwrap_or(default_closer)
        .to_owned();
    Some((stray_is_header, outer_closer))
}

fn mask_literal_spans(source: &str) -> Option<String> {
    if !source.contains("@@") && !source.contains("@<") {
        return None;
    }
    let bytes = source.as_bytes();
    let mut masked = bytes.to_vec();
    let mut cursor = 0usize;
    while let Some(rel) = bytes[cursor..]
        .windows(2)
        .position(|window| window == b"@@")
    {
        let start = cursor + rel;
        let content_start = start + 2;
        let end = bytes[content_start..]
            .windows(2)
            .position(|window| window == b"@@")
            .map_or(bytes.len(), |rel| content_start + rel + 2);
        mask_span(&mut masked, start, end);
        cursor = end;
    }
    let mut line_start = 0usize;
    while line_start < bytes.len() {
        let line_end = bytes[line_start..]
            .iter()
            .position(|byte| matches!(byte, b'\n' | 0x1f))
            .map_or(bytes.len(), |rel| line_start + rel);
        let mut cursor = line_start;
        while let Some(rel) = bytes[cursor..line_end]
            .windows(2)
            .position(|window| window == b"@<")
        {
            let start = cursor + rel;
            cursor = start + 2;
            if let Some(close_rel) = bytes[cursor..line_end]
                .windows(2)
                .position(|window| window == b">@")
            {
                let end = cursor + close_rel + 2;
                mask_span(&mut masked, start, end);
                cursor = end;
            }
        }
        line_start = line_end + 1;
    }
    Some(String::from_utf8(masked).expect("masking ASCII bytes preserves UTF-8"))
}

fn mask_span(masked: &mut [u8], start: usize, end: usize) {
    for slot in &mut masked[start..end] {
        if slot.is_ascii() {
            *slot = b'x';
        }
    }
}

pub(super) fn nested_table_surplus_closer_header(source: &str) -> Option<bool> {
    let masked = mask_literal_spans(source);
    let source = masked.as_deref().unwrap_or(source);
    let mut cursor = 0usize;
    while let Some(rel) = find_ignore_ascii_case(&source[cursor..], "[[/table]]") {
        let close_pos = cursor + rel;
        if let Some(Some(is_header)) = surplus_closer_header_at(source, close_pos) {
            return Some(is_header);
        }
        cursor = close_pos + 1;
    }
    None
}

fn surplus_closer_header_at(source: &str, close_pos: usize) -> Option<Option<bool>> {
    let before = source[..close_pos].trim_end_matches(WIKIDOT_ROW_TRIM_CHARS);
    let before = strip_ascii_suffix_ignore_case(before, "[[/row]]")?;
    let before = before.trim_end_matches(WIKIDOT_ROW_TRIM_CHARS);
    let (before, is_header) = strip_ascii_suffix_ignore_case(before, "[[/hcell]]")
        .map(|rest| (rest, true))
        .or_else(|| {
            strip_ascii_suffix_ignore_case(before, "[[/cell]]").map(|rest| (rest, false))
        })?;
    let before = before.trim_end_matches(WIKIDOT_ROW_TRIM_CHARS);
    if strip_ascii_suffix_ignore_case(before, "[[/row]]").is_some() {
        return Some(Some(is_header));
    }
    let lower = before.to_ascii_lowercase();
    let row_pos = lower.rfind("[[/row]]")?;
    if before[row_pos + "[[/row]]".len()..].contains("[[") {
        return Some(None);
    }
    Some(Some(is_header))
}

fn trailing_closer_pair_cut(text: &str) -> Option<(usize, String)> {
    const PAIR: &str = "[[/cell]][[/row]]";

    let trimmed = text.trim_end();
    let pair_start = trimmed.len().checked_sub(PAIR.len())?;
    let suffix = trimmed.get(pair_start..)?;
    let cut = trimmed[..pair_start].trim_end().len();
    (suffix.eq_ignore_ascii_case(PAIR) && !trimmed[..pair_start].trim().is_empty())
        .then_some((cut, trimmed[pair_start..].to_owned()))
}

fn truncate_text_run<'t>(run: Vec<Element<'t>>, cut: usize) -> Vec<Element<'t>> {
    let mut kept: Vec<Element<'t>> = Vec::new();
    let mut cursor = 0usize;
    for element in run {
        let piece = straddle_tail_text(&element).expect("run elements are text");
        cursor += piece.len();
        if cursor <= cut {
            kept.push(element);
        }
    }
    kept
}

fn splice_trailing_closer_pair<'t>(
    elements: &mut Vec<Element<'t>>,
    run_start: usize,
    table_idx: usize,
    children: Vec<Element<'t>>,
    text: &str,
) -> Option<()> {
    let (cut, pair_text) = trailing_closer_pair_cut(text)?;
    let run: Vec<Element<'t>> = elements.splice(run_start..table_idx, []).collect();
    let kept = truncate_text_run(run, cut);
    let kept_len = kept.len();
    elements.splice(run_start..run_start, kept);
    let new_table_idx = run_start + kept_len;
    elements.remove(new_table_idx + 1);
    elements.extend(children);
    elements.push(Element::Text(Cow::Owned(pair_text)));
    Some(())
}

pub(super) fn repair_nested_table_foster_trailing_closers<'t>(
    elements: &mut Vec<Element<'t>>,
) {
    let Some(table_idx) = elements
        .iter()
        .position(|element| matches!(element, Element::Table(_)))
    else {
        return;
    };
    if elements.len() != table_idx + 2 {
        return;
    }
    let paragraph_children = match &elements[table_idx + 1] {
        Element::Container(container)
            if container.ctype() == ContainerType::Paragraph =>
        {
            Some(
                container
                    .elements()
                    .iter()
                    .map(Element::to_owned)
                    .collect::<Vec<_>>(),
            )
        }
        _ => None,
    };
    let Some(children) = paragraph_children else {
        return;
    };
    let mut run_start = table_idx;
    while run_start > 0 && matches!(elements[run_start - 1], Element::Text(_)) {
        run_start -= 1;
    }
    if run_start == table_idx {
        return;
    }
    let mut text = String::new();
    for element in &elements[run_start..table_idx] {
        text.push_str(&straddle_tail_text(element).expect("run elements are text"));
    }
    let _ = splice_trailing_closer_pair(elements, run_start, table_idx, children, &text);
}

pub(super) fn append_nested_table_stray_outer_closer<'t>(
    elements: &mut Vec<Element<'t>>,
    outer_closer: String,
) {
    let Some(table_idx) = elements
        .iter()
        .position(|element| matches!(element, Element::Table(_)))
    else {
        return;
    };
    let tail: Vec<Element<'t>> = elements.drain(table_idx + 1..).collect();
    elements.push(Element::Text(Cow::Borrowed("\n")));
    let has_tail = !tail.is_empty();
    for item in tail {
        match item {
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph =>
            {
                let children: Vec<Element<'t>> = (*container).into();
                elements.extend(children);
            }
            other => elements.push(other),
        }
    }
    if has_tail {
        elements.push(Element::LineBreak);
    }
    elements.push(Element::Text(Cow::Owned(outer_closer)));
}

/// REFCORR272 (#754): when a cell's nested failed table ejected a trailing
/// `[[/cell]][[/row]]` / `[[/hcell]][[/row]]` residual and the same outer row
/// immediately continues with sibling `[[cell]]`/`[[hcell]]` cells, keep that
/// sibling cell markup literal inside cell 1 instead of splitting into extra
/// `<td>`/`<th>` cells.
pub(super) fn absorb_nested_failed_table_sibling_cells<'t>(
    full_text: &str,
    cells: &mut Vec<TableCell<'t>>,
    cell_spans: &[(usize, usize)],
    row_source_end: usize,
) {
    if cells.len() < 2 || cell_spans.len() != cells.len() {
        return;
    }
    let first_len = cells[0].elements.len();
    if first_len < 2 {
        return;
    }
    let has_table_and_residual = matches!(
        (&cells[0].elements[first_len - 2], &cells[0].elements[first_len - 1]),
        (Element::Table(_), Element::Text(text)) if {
            let trimmed = text.trim_matches(['\n', '\r', ' ', '\t']);
            trimmed.eq_ignore_ascii_case("[[/cell]][[/row]]")
                || trimmed.eq_ignore_ascii_case("[[/hcell]][[/row]]")
        }
    );
    if !has_table_and_residual {
        return;
    }
    let (cell0_start, cell0_end) = cell_spans[0];
    let (cell1_start, _) = cell_spans[1];
    let Some(between) = full_text.get(cell0_end..cell1_start) else {
        return;
    };
    if !between.chars().all(char::is_whitespace) {
        return;
    }
    let Some(cell0_slice) = full_text.get(cell0_start..cell0_end) else {
        return;
    };
    let closer_len = if strip_ascii_suffix_ignore_case(cell0_slice, "[[/cell]]").is_some()
    {
        9
    } else if strip_ascii_suffix_ignore_case(cell0_slice, "[[/hcell]]").is_some() {
        10
    } else {
        return;
    };
    let sib_start = cell0_end - closer_len;
    let Some(sib_slice) = full_text.get(sib_start..row_source_end) else {
        return;
    };
    if strip_ascii_suffix_ignore_case(sib_slice, "[[/row]]").is_none() {
        return;
    }
    let leading_newline = matches!(
        &cells[0].elements[first_len - 1],
        Element::Text(text) if text.starts_with('\n')
    );
    let replacement = if leading_newline {
        format!("\n{sib_slice}")
    } else {
        sib_slice.to_owned()
    };
    cells[0].elements[first_len - 1] = Element::Text(Cow::Owned(replacement));
    cells.drain(1..);
}

pub(super) fn strip_cell_paragraph_boundaries(elements: &mut Vec<Element<'_>>) {
    let mut leading_empty = 0;
    for index in 0..elements.len() {
        let keep_break_before_align = next_content_is_align(elements, index);
        let Element::Container(paragraph) = &mut elements[index] else {
            break;
        };
        if paragraph.ctype() != ContainerType::Paragraph {
            break;
        }
        trim_cell_paragraph(paragraph.elements_mut(), keep_break_before_align);
        if !paragraph.elements().is_empty() {
            break;
        }
        leading_empty += 1;
    }
    if leading_empty > 0 {
        elements.drain(..leading_empty);
    }

    while let Some(Element::Container(paragraph)) = elements.last_mut() {
        if paragraph.ctype() != ContainerType::Paragraph {
            break;
        }
        trim_cell_whitespace(paragraph.elements_mut());
        if !paragraph.elements().is_empty() {
            break;
        }
        elements.pop();
    }
}

pub(super) fn next_content_is_align(elements: &[Element<'_>], index: usize) -> bool {
    elements[index + 1..]
        .iter()
        .find(|element| {
            !matches!(element, Element::Delayed(delayed) if delayed.is_suppression_seam())
        })
        .is_some_and(is_align_block)
}

pub(super) fn is_align_block(element: &Element<'_>) -> bool {
    match element {
        Element::Container(container) => {
            matches!(container.ctype(), ContainerType::Align(_))
        }
        Element::Partial(PartialElement::WikidotBlockOpen(
            WikidotBlockShell::Align { .. },
        )) => true,
        _ => false,
    }
}

pub(super) fn trim_cell_paragraph(
    elements: &mut Vec<Element<'_>>,
    keep_trailing_break: bool,
) {
    let had_trailing_break = elements
        .iter()
        .rev()
        .find(|element| {
            !matches!(element, Element::Delayed(delayed) if delayed.is_suppression_seam())
        })
        .is_some_and(|element| *element == Element::LineBreak);
    trim_cell_whitespace(elements);
    if keep_trailing_break
        && had_trailing_break
        && !elements.is_empty()
        && !matches!(elements.last(), Some(Element::LineBreak))
    {
        elements.push(Element::LineBreak);
    }
}

pub(super) fn trim_cell_whitespace(elements: &mut Vec<Element<'_>>) {
    let skippable = |element: &Element<'_>| match element {
        Element::LineBreak => true,
        Element::Text(text) => text.chars().all(|character| {
            matches!(character, ' ' | '\t' | '\n' | '\r' | '\0' | '\u{000b}')
        }),
        Element::Delayed(delayed) => delayed.is_suppression_seam(),
        _ => false,
    };
    let start = elements
        .iter()
        .position(|element| !skippable(element))
        .unwrap_or(elements.len());
    let end = elements
        .iter()
        .rposition(|element| !skippable(element))
        .map_or(start, |index| index + 1);

    elements.truncate(end);
    if start > 0 {
        elements.drain(..start);
    }
}

pub(super) fn unwrap_single_cell_paragraph(elements: &mut Vec<Element<'_>>) {
    if elements.len() != 1 {
        return;
    }
    let Some(paragraph) = take_container_if(elements, 0, |paragraph| {
        paragraph.ctype() == ContainerType::Paragraph
            && !paragraph
                .elements()
                .iter()
                .any(|element| matches!(element, Element::Html { .. }))
    }) else {
        return;
    };
    *elements = (*paragraph).into();
}

pub(super) fn unwrap_cell_paragraphs_around_aligned_images(
    elements: &mut Vec<Element<'_>>,
    body_source: &str,
) {
    let is_paragraph = |element: &Element<'_>| {
        matches!(
            element,
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
                    && container.attributes().get().is_empty()
        )
    };
    let mut has_image = false;
    let one_paragraph = elements.iter().all(|element| {
        let image = matches!(element, Element::Image(image) if image.alignment.is_some());
        has_image |= image;
        image || is_paragraph(element)
    });
    let has_empty_quoted_row = body_source
        .trim()
        .lines()
        .any(|line| line.starts_with('>') && line.trim_start_matches('>') == " ");
    if !one_paragraph || !has_image || has_empty_quoted_row {
        return;
    }
    for index in [elements.len() - 1, 0] {
        if is_paragraph(&elements[index])
            && let Element::Container(paragraph) = elements.remove(index)
        {
            elements.splice(index..index, Vec::from(*paragraph));
        }
    }
}

pub(super) fn is_centered_paragraph(element: &Element<'_>) -> bool {
    let Element::Container(container) = element else {
        return false;
    };
    container.ctype() == ContainerType::Paragraph
        && container
            .attributes()
            .get()
            .get("style")
            .is_some_and(|style| style.as_ref() == "text-align: center;")
}

pub(super) fn unwrap_cell_paragraph_before_centered(elements: &mut Vec<Element<'_>>) {
    if elements.len() < 2 || !is_centered_paragraph(&elements[1]) {
        return;
    }
    let Some(paragraph) = take_container_if(elements, 0, |paragraph| {
        paragraph.ctype() == ContainerType::Paragraph
            && paragraph.attributes().get().is_empty()
            && !paragraph
                .elements()
                .iter()
                .any(|element| matches!(element, Element::Html { .. }))
    }) else {
        return;
    };
    let mut unwrapped: Vec<Element<'_>> = (*paragraph).into();
    unwrapped.push(text!("\n"));
    elements.splice(0..0, unwrapped);
}

/// Whether the pre-trim cell body starts with a paragraph ending in a line
/// break that a dissolved (all-empty) explicit list directly follows: the
/// stack kept that paragraph wrapped (body gathers suppress the toplevel
/// dissolved pre-candidate) and the dissolve break sits beside it. A
/// blank-line separation leaves the paragraph ending without the break,
/// which stays wrapped to match live.
pub(super) fn cell_starts_with_dissolved_pre(elements: &[Element<'_>]) -> bool {
    let Some(Element::Container(paragraph)) = elements.first() else {
        return false;
    };
    if paragraph.ctype() != ContainerType::Paragraph {
        return false;
    }
    let ends_with_break = paragraph
        .elements()
        .iter()
        .rev()
        .find(|element| {
            !matches!(element, Element::Delayed(delayed) if delayed.is_suppression_seam())
        })
        .is_some_and(|element| *element == Element::LineBreak);
    ends_with_break
        && matches!(
            elements.get(1),
            Some(Element::LineBreak) | Some(Element::Text(_))
        )
}

/// Whether the pre-trim cell body starts with the break an all-empty
/// explicit list dissolved to, followed by content (live keeps it in a
/// cell; the cell trims would otherwise drop it).
pub(super) fn cell_starts_with_dissolved_leading(elements: &[Element<'_>]) -> bool {
    elements.first() == Some(&Element::LineBreak)
        && matches!(elements.get(1), Some(Element::Text(_)))
}

/// Live keeps the text before a dissolved explicit list in an advanced
/// cell bare like the text before a formed list (`x<br>`, or `x<br>y`
/// when content follows). The stack leaves it wrapped, so unwrap the
/// head paragraph and restore the single break the dissolve stands for.
pub(super) fn unwrap_cell_paragraph_before_dissolved_break(
    elements: &mut Vec<Element<'_>>,
) {
    if elements.is_empty() {
        return;
    }
    let Some(paragraph) = take_container_if(elements, 0, |paragraph| {
        paragraph.ctype() == ContainerType::Paragraph
    }) else {
        return;
    };
    let contents: Vec<Element<'_>> = (*paragraph).into();
    let at = contents.len();
    elements.splice(0..0, contents);
    elements.insert(at, Element::LineBreak);
}

pub(super) fn resplice_demoted_row_cells<'t>(rows: &mut Vec<TableRow<'t>>) -> bool {
    let mut split_any = false;
    let mut idx = 0;
    while idx < rows.len() {
        if let Some(cell) = rows[idx].cells.last_mut()
            && let Some((prefix, header, content)) = demoted_row_split(cell)
        {
            cell.elements = prefix;
            let new_cell = TableCell {
                header,
                column_span: NonZeroU32::MIN,
                align: None,
                attributes: AttributeMap::new(),
                elements: content,
            };
            rows.insert(
                idx + 1,
                TableRow {
                    attributes: AttributeMap::new(),
                    cells: vec![new_cell],
                },
            );
            split_any = true;
        }
        idx += 1;
    }
    split_any
}

fn demoted_row_opener_end(text: &str, after: usize) -> Option<usize> {
    let rest = &text[after..];
    if rest.starts_with("]]") {
        return Some(after + 2);
    }
    if !rest.starts_with([' ', '\t']) {
        return None;
    }
    let close = find_ignore_ascii_case(rest, "]]")?;
    let attrs = &rest[..close];
    if attrs.contains(['[', ']']) {
        return None;
    }
    Some(after + close + 2)
}

fn demoted_row_split<'t>(
    cell: &TableCell<'t>,
) -> Option<(Vec<Element<'t>>, bool, Vec<Element<'t>>)> {
    let mut text = String::new();
    for element in &cell.elements {
        if let Element::Text(fragment) = element {
            text.push_str(fragment);
        }
    }
    let mut cursor = 0usize;
    while let Some(rel) = find_ignore_ascii_case(&text[cursor..], "[[row") {
        let pos = cursor + rel;
        let after = pos + "[[row".len();
        let Some(opener_end) = demoted_row_opener_end(&text, after) else {
            cursor = after;
            continue;
        };
        let rest = text[opener_end..].trim_start_matches(WIKIDOT_ROW_TRIM_CHARS);
        let Some(content) = strip_ascii_prefix_ignore_case(rest, "[[cell]]")
            .or_else(|| strip_ascii_prefix_ignore_case(rest, "[[hcell]]"))
        else {
            cursor = after;
            continue;
        };
        if content.is_empty()
            || find_ignore_ascii_case(content, "[[/cell]]").is_some()
            || find_ignore_ascii_case(content, "[[/hcell]]").is_some()
        {
            return None;
        }
        let content_start = text.len() - content.len();
        let mut marker_idx = None;
        let mut text_index = 0usize;
        for (idx, element) in cell.elements.iter().enumerate() {
            if let Element::Text(fragment) = element {
                if pos >= text_index && pos < text_index + fragment.len() {
                    marker_idx = Some(idx);
                    break;
                }
                text_index += fragment.len();
            }
        }
        let marker_idx = marker_idx?;
        let mut prefix: Vec<Element<'t>> = Vec::new();
        let mut content_elements: Vec<Element<'t>> = Vec::new();
        let mut acc = 0usize;
        let mut in_content = false;
        for (idx, element) in cell.elements.iter().enumerate() {
            match element {
                Element::Text(fragment) => {
                    let span_start = acc;
                    acc += fragment.len();
                    if idx < marker_idx || span_start < pos {
                        let take = (pos - span_start).min(fragment.len());
                        prefix.extend((take > 0).then(|| {
                            Element::Text(Cow::Owned(fragment[..take].to_owned()))
                        }));
                    }
                    if acc > content_start {
                        in_content = true;
                        let piece = fragment
                            .get(content_start.saturating_sub(span_start)..)
                            .expect("split content start is a fragment boundary");
                        content_elements.extend(
                            (!piece.is_empty())
                                .then(|| Element::Text(Cow::Owned(piece.to_owned()))),
                        );
                    }
                }
                _ => {
                    if idx < marker_idx {
                        prefix.push(element.clone());
                    } else if in_content || acc >= content_start {
                        content_elements.push(element.clone());
                    } else {
                        return None;
                    }
                }
            }
        }
        debug_assert!(!content_elements.is_empty());
        return Some((prefix, cell.header, content_elements));
    }
    None
}

fn borrowed_table_trailing_children(children: &[Element<'_>]) -> bool {
    if children
        .iter()
        .all(|element| matches!(element, Element::Text(_)))
    {
        return true;
    }
    matches!(children.first(), Some(Element::LineBreak))
        && children[1..]
            .iter()
            .all(|element| matches!(element, Element::Text(_)))
}

pub(super) fn borrowed_table_trailing_shape(elements: &[Element<'_>]) -> bool {
    let Some(table_idx) = elements
        .iter()
        .rposition(|element| matches!(element, Element::Table(_)))
    else {
        return false;
    };
    let trailing = &elements[table_idx + 1..];
    match trailing {
        [] => true,
        [Element::Container(container)] => {
            container.ctype() == ContainerType::Paragraph
                && borrowed_table_trailing_children(container.elements())
        }
        _ => trailing
            .iter()
            .all(|element| matches!(element, Element::Text(_))),
    }
}

pub(super) fn append_borrowed_table_cell_closer<'t>(
    elements: &mut Vec<Element<'t>>,
    closer: &str,
) {
    if !borrowed_table_trailing_shape(elements) {
        return;
    }
    let table_idx = elements
        .iter()
        .rposition(|element| matches!(element, Element::Table(_)))
        .expect("trailing shape checked");
    let trailing = elements.split_off(table_idx + 1);
    elements.push(Element::Text(Cow::Borrowed("\n")));
    for element in trailing {
        if let Element::Container(container) = element {
            let children: Vec<Element<'t>> = (*container).into();
            elements.extend(children);
        } else {
            elements.push(element);
        }
    }
    elements.push(Element::Text(Cow::Owned(closer.to_owned())));
}

pub(super) fn take_borrowed_pair_residual<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    let Some(table_idx) = elements
        .iter()
        .rposition(|element| matches!(element, Element::Table(_)))
    else {
        return false;
    };
    let trailing = &elements[table_idx + 1..];
    let Some(Element::Text(text)) = trailing.first() else {
        return false;
    };
    if !is_cell_row_closer_pair(text) {
        return false;
    }
    let rest_ok = match &trailing[1..] {
        [] => true,
        [Element::Container(container)] => container.ctype() == ContainerType::Paragraph,
        _ => false,
    };
    if !rest_ok {
        return false;
    }
    if stray_table_text_in(&elements[..=table_idx])
        || stray_table_text_in(&elements[table_idx + 2..])
    {
        return false;
    }
    elements.remove(table_idx + 1);
    true
}

fn stray_table_text_in(elements: &[Element<'_>]) -> bool {
    let mut text = String::new();
    collect_element_text(elements, &mut text);
    let lower = text.to_ascii_lowercase();
    [
        "[[table",
        "[[/table]]",
        "[[row]]",
        "[[/row]]",
        "[[cell]]",
        "[[/cell]]",
        "[[hcell]]",
        "[[/hcell]]",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

fn collect_element_text(elements: &[Element<'_>], out: &mut String) {
    for element in elements {
        match element {
            Element::Text(text) => out.push_str(text),
            Element::Container(container) => {
                collect_element_text(container.elements(), out)
            }
            Element::Table(table) => {
                for row in &table.rows {
                    for cell in &row.cells {
                        collect_element_text(&cell.elements, out);
                    }
                }
            }
            Element::List { items, .. } => {
                for item in items.iter() {
                    match item {
                        crate::tree::ListItem::Elements { elements, .. } => {
                            collect_element_text(elements, out);
                        }
                        crate::tree::ListItem::SubList { element } => {
                            collect_element_text(
                                std::slice::from_ref(element.as_ref()),
                                out,
                            );
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

pub(super) enum BorrowedRowCloserAppend {
    NotAppended,
    RowOnly,
    Pair(String),
}

pub(super) fn append_borrowed_table_row_closer<'r, 't>(
    parser: &Parser<'r, 't>,
    cells: &mut [TableCell<'t>],
    cell_spans: &[(usize, usize)],
    row_source_end: usize,
) -> BorrowedRowCloserAppend {
    append_borrowed_table_row_closer_attempt(parser, cells, cell_spans, row_source_end)
        .unwrap_or(BorrowedRowCloserAppend::NotAppended)
}

fn borrowed_pair_cell_closer(closer: &str) -> Option<Option<String>> {
    if closer.eq_ignore_ascii_case("[[/row]]") {
        return Some(None);
    }
    is_cell_row_closer_pair(closer).then(|| {
        let cell_len = if strip_ascii_prefix_ignore_case(closer, "[[/hcell]]").is_some() {
            "[[/hcell]]".len()
        } else {
            "[[/cell]]".len()
        };
        Some(closer[..cell_len].to_owned())
    })
}

fn append_borrowed_table_row_closer_attempt<'r, 't>(
    parser: &Parser<'r, 't>,
    cells: &mut [TableCell<'t>],
    cell_spans: &[(usize, usize)],
    row_source_end: usize,
) -> Option<BorrowedRowCloserAppend> {
    let &(_, cell_end) = cell_spans
        .last()
        .expect("borrowed row closer requires a completed cell span");
    let between = parser
        .full_text()
        .inner()
        .get(cell_end..row_source_end)
        .expect("cell span within row source");
    let closer = between.trim_matches(WIKIDOT_ROW_TRIM_CHARS);
    let pair_cell_closer = borrowed_pair_cell_closer(closer)?;
    let cell = cells
        .last_mut()
        .expect("non-empty cells checked before borrowed row closer");
    let ends_with_cell_closer = matches!(
        cell.elements.last(),
        Some(Element::Text(text))
            if strip_ascii_suffix_ignore_case(text, "[[/cell]]").is_some()
                || strip_ascii_suffix_ignore_case(text, "[[/hcell]]").is_some()
    );
    if !ends_with_cell_closer
        || parser.wikidot_borrowed_table_cell_closers_remaining() > 0
        || !parser.take_wikidot_borrowed_table_row_closer()
    {
        return None;
    }
    cell.elements
        .push(Element::Text(Cow::Owned(closer.to_owned())));
    Some(match pair_cell_closer {
        Some(cell_part) => BorrowedRowCloserAppend::Pair(cell_part),
        None => BorrowedRowCloserAppend::RowOnly,
    })
}

#[cfg(test)]
mod coverage_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        ListItem, ListType, WikidotBlockCloseKind, WikidotTrailingRawShape,
    };

    fn with_parser<R>(input: &str, run: impl FnOnce(&Parser<'_, '_>) -> R) -> R {
        let tokenization = crate::tokenize(input);
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser
            .step()
            .expect("first token should follow input start");
        run(&parser)
    }

    fn cell(elements: Vec<Element<'static>>) -> TableCell<'static> {
        TableCell {
            header: false,
            column_span: NonZeroU32::MIN,
            align: None,
            attributes: AttributeMap::new(),
            elements,
        }
    }

    fn cell_element(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Partial(PartialElement::TableCell(Box::new(cell(elements))))
    }

    fn list_element(ltype: ListType, items: Vec<ListItem<'static>>) -> Element<'static> {
        Element::List {
            ltype,
            attributes: AttributeMap::new(),
            items: Box::new(items),
            wikidot_explicit_block: false,
            wikidot_unclosed: false,
            wikidot_marker_head_spawn: false,
        }
    }

    fn elements_item(elements: Vec<Element<'static>>) -> ListItem<'static> {
        ListItem::Elements {
            attributes: AttributeMap::new(),
            elements: Box::new(elements),
        }
    }

    fn table_element() -> Element<'static> {
        Element::Table(Box::new(Table {
            table_type: TableType::Advanced,
            attributes: AttributeMap::new(),
            rows: Vec::new(),
        }))
    }

    fn block_open() -> Element<'static> {
        Element::Partial(PartialElement::WikidotBlockOpen(WikidotBlockShell::Div {
            head: 0,
            attributes: AttributeMap::new(),
            scored: false,
            outer_close_eof: false,
        }))
    }

    fn block_close() -> Element<'static> {
        Element::Partial(PartialElement::WikidotBlockClose(
            WikidotBlockCloseKind::Div {
                head: 0,
                scored: false,
                keep_trailing_break: false,
                trailing_raw: WikidotTrailingRawShape::Other,
                pipe_suffix_spaced: false,
                joins_line_rule: false,
            },
        ))
    }

    fn centered_paragraph() -> Element<'static> {
        let mut attributes = AttributeMap::new();
        assert!(attributes.insert("style", cow!("text-align: center;")));
        Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![text!("center")],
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

    #[test]
    fn cross_li_wrap_outer_covers_sublist_and_nested_list() {
        let inner = text!("inner");
        let outer = list_element(
            ListType::Bullet,
            vec![ListItem::SubList {
                element: Box::new(list_element(
                    ListType::Bullet,
                    vec![elements_item(vec![text!("nested")])],
                )),
            }],
        );
        let wrapped = cross_li_wrap_outer(Some(outer), inner.clone());
        assert_eq!(wrapped, vec![inner.clone()]);

        let nested_list =
            list_element(ListType::Bullet, vec![elements_item(vec![text!("deep")])]);
        let outer = list_element(
            ListType::Bullet,
            vec![elements_item(vec![text!("head"), nested_list.clone()])],
        );
        let wrapped = cross_li_wrap_outer(Some(outer), inner.clone());
        assert!(matches!(
            wrapped.as_slice(),
            [Element::List { items, .. }]
                if matches!(
                    items.as_slice(),
                    [ListItem::Elements { elements, .. }]
                        if elements.as_slice() == vec![text!("head"), inner]
                )
        ));
    }

    #[test]
    fn splice_helpers_cover_sublist_and_non_list_paths() {
        let nested = list_element(
            ListType::Bullet,
            vec![elements_item(vec![text!("x"), Element::LineBreak])],
        );
        let mut items = vec![ListItem::SubList {
            element: Box::new(nested),
        }];
        trim_spliced_li_close_break_items(&mut items);
        assert!(matches!(
            items.as_slice(),
            [ListItem::SubList { element }]
                if matches!(
                    element.as_ref(),
                    Element::List { items, .. }
                        if matches!(
                            items.as_slice(),
                            [ListItem::Elements { elements, .. }]
                                if elements.as_slice() == vec![text!("x")]
                        )
                )
        ));

        let mut empty_items: Vec<ListItem<'static>> = Vec::new();
        trim_spliced_li_close_break_items(&mut empty_items);
        assert!(empty_items.is_empty());

        let flattened = flatten_list_item(ListItem::SubList {
            element: Box::new(text!("sub")),
        });
        assert_eq!(flattened, vec![text!("sub")]);

        let carrying = list_element(
            ListType::Bullet,
            vec![ListItem::SubList {
                element: Box::new(list_element(
                    ListType::Bullet,
                    vec![elements_item(vec![text!("[[cell]]")])],
                )),
            }],
        );
        assert!(list_carries_splice_tokens(&carrying));
        assert!(!list_carries_splice_tokens(&text!("plain")));
    }

    #[test]
    fn push_foster_run_covers_nonempty_and_whitespace_runs() {
        let mut run = vec![text!("content")];
        let mut pre = Vec::new();
        push_foster_run(&mut run, &mut pre);
        assert!(run.is_empty());
        assert_eq!(pre.len(), 1);

        let mut run = vec![text!("   ")];
        let mut pre = Vec::new();
        push_foster_run(&mut run, &mut pre);
        assert!(run.is_empty());
        assert!(pre.is_empty());

        let fixed = partition_wikidot_foster(vec![text!("tail")]);
        assert_eq!(fixed.len(), 1);
    }

    #[test]
    fn extract_table_cells_covers_transfer_and_fresh_tail_branches() {
        with_parser("ab", |parser| {
            let elements = vec![
                cell_element(vec![text!("a")]),
                list_element(ListType::Bullet, vec![elements_item(vec![text!("b")])]),
            ];
            let result = extract_table_cells(
                parser,
                elements,
                false,
                Some(text!("transfer")),
                false,
                Vec::new(),
                None,
                &[],
                0,
            );
            let (cells, residuals, foster) = result.expect("transfer row parses");
            assert_eq!(cells.len(), 1);
            assert!(residuals.is_empty());
            assert_eq!(foster.len(), 2);

            let elements = vec![
                cell_element(vec![text!("a"), Element::LineBreak]),
                list_element(ListType::Bullet, vec![elements_item(vec![text!("fresh")])]),
            ];
            let result = extract_table_cells(
                parser,
                elements,
                false,
                None,
                true,
                Vec::new(),
                None,
                &[],
                0,
            );
            let (cells, residuals, foster) = result.expect("fresh tail parses");
            assert_eq!(cells.len(), 1);
            assert!(residuals.is_empty());
            assert_eq!(foster.len(), 1);
            assert_eq!(cells[0].elements, vec![text!("a")]);

            let result = extract_table_cells(
                parser,
                Vec::new(),
                false,
                Some(text!("leftover")),
                false,
                Vec::new(),
                None,
                &[],
                0,
            );
            let (cells, residuals, foster) = result.expect("leftover transfer parses");
            assert!(cells.is_empty());
            assert!(residuals.is_empty());
            assert_eq!(foster.len(), 1);

            let result = extract_table_cells(
                parser,
                Vec::new(),
                false,
                None,
                true,
                Vec::new(),
                None,
                &[],
                0,
            );
            assert!(result.is_ok());
        });
    }

    #[test]
    fn extract_table_cells_covers_open_div_foster_paths() {
        with_parser("abc", |parser| {
            let splice_list = list_element(
                ListType::Bullet,
                vec![
                    elements_item(vec![text!("pre[[")]),
                    elements_item(vec![text!("head"), block_open()]),
                    elements_item(vec![text!("rest")]),
                ],
            );
            let elements = vec![
                cell_element(vec![text!("cell")]),
                splice_list.clone(),
                block_open(),
                block_close(),
                block_close(),
            ];
            let result = extract_table_cells(
                parser,
                elements,
                false,
                None,
                true,
                Vec::new(),
                None,
                &[],
                0,
            );
            let (cells, residuals, foster) = result.expect("div foster parses");
            assert_eq!(cells.len(), 1);
            assert!(residuals.is_empty());
            assert!(foster.len() >= 2);

            let elements =
                vec![cell_element(vec![text!("cell")]), splice_list, block_open()];
            let result = extract_table_cells(
                parser,
                elements,
                false,
                None,
                true,
                Vec::new(),
                None,
                &[],
                0,
            );
            let (_, _, foster) = result.expect("unclosed div parses");
            assert!(foster.len() >= 2);

            let elements = vec![
                cell_element(vec![text!("cell")]),
                list_element(ListType::Numbered, vec![elements_item(vec![text!("x")])]),
            ];
            let result = extract_table_cells(
                parser,
                elements,
                false,
                None,
                false,
                Vec::new(),
                None,
                &[],
                0,
            );
            assert!(result.is_ok());
        });
    }

    #[test]
    fn normalize_cell_lead_covers_sublist_and_paragraph_paths() {
        let list = list_element(
            ListType::Bullet,
            vec![ListItem::SubList {
                element: Box::new(list_element(
                    ListType::Bullet,
                    vec![elements_item(vec![text!("item")])],
                )),
            }],
        );
        let mut elements = vec![
            paragraph(vec![text!("lead"), Element::LineBreak]),
            list.clone(),
        ];
        normalize_wikidot_cell_lead_before_scored_list(&mut elements, "lead\n[[ul_]]\n");
        assert_eq!(elements, vec![text!("lead"), list.clone()]);

        let para_list = list_element(
            ListType::Bullet,
            vec![elements_item(vec![paragraph(vec![text!("inside")])])],
        );
        let mut elements = vec![text!("lead"), para_list.clone()];
        normalize_wikidot_cell_lead_before_scored_list(&mut elements, "lead\n[[ul_]]\n");
        assert_eq!(elements.len(), 2);

        let mut elements = vec![
            paragraph(vec![text!("lead"), Element::LineBreak]),
            para_list,
        ];
        normalize_wikidot_cell_lead_before_scored_list(&mut elements, "lead\n[[ul_]]\n");
        assert_eq!(elements.len(), 2);
        assert!(matches!(
            &elements[0],
            Element::Container(c) if c.elements() == [text!("lead")]
        ));

        let mut elements = vec![list.clone()];
        normalize_wikidot_cell_lead_before_scored_list(&mut elements, "lead\n[[ul_]]\n");
        assert_eq!(elements, vec![list]);
    }

    #[test]
    fn nested_table_residual_helpers_cover_guard_paths() {
        let mut elements = vec![Element::Table(Box::new(Table {
            table_type: TableType::Advanced,
            attributes: AttributeMap::new(),
            rows: vec![TableRow {
                attributes: AttributeMap::new(),
                cells: Vec::new(),
            }],
        }))];
        lift_triple_nested_table_stray_closer(&mut elements);
        assert_eq!(elements.len(), 1);

        let mut elements = vec![Element::Table(Box::new(Table {
            table_type: TableType::Advanced,
            attributes: AttributeMap::new(),
            rows: Vec::new(),
        }))];
        lift_triple_nested_table_stray_closer(&mut elements);
        assert_eq!(elements.len(), 1);

        let mut elements = vec![
            table_element(),
            text!("[[/cell]]\n\n[[/row]]"),
            text!("after"),
        ];
        relocate_nested_failed_table_cell_residual(&mut elements);
        assert!(elements.iter().any(|el| matches!(el, Element::LineBreak)));
        assert!(elements.iter().any(|el| el == &text!("[[/row]]")));

        let mut elements = vec![text!("no table")];
        append_nested_table_stray_outer_closer(&mut elements, "[[/cell]]".into());
        assert_eq!(elements, vec![text!("no table")]);

        let mut elements = vec![
            table_element(),
            paragraph(vec![text!("tail")]),
            text!("extra"),
        ];
        append_nested_table_stray_outer_closer(&mut elements, "[[/cell]]".into());
        assert!(elements.iter().any(|el| el == &text!("[[/cell]]")));

        let mut elements = vec![
            table_element(),
            paragraph(vec![text!("tail")]),
            text!("extra"),
        ];
        relocate_nested_failed_table_cell_residual(&mut elements);
        assert_eq!(elements.len(), 3);

        let mut elements = vec![
            Element::Partial(PartialElement::WikidotFoster(Box::new(vec![
                text!("[[/hcell]]"),
                Element::LineBreak,
            ]))),
            table_element(),
        ];
        assert_eq!(
            consume_nested_table_stray_cell_closer(
                &mut elements,
                "[[/hcell]][[/cell]]",
                false
            ),
            Some((true, "[[/cell]]".to_owned()))
        );
        assert_eq!(elements.len(), 1);

        let mut elements = vec![
            Element::Partial(PartialElement::WikidotFoster(Box::new(vec![text!(
                "plain"
            )]))),
            table_element(),
        ];
        assert_eq!(
            consume_nested_table_stray_cell_closer(&mut elements, "[[/cell]]", false),
            None
        );
    }

    #[test]
    fn absorb_sibling_cells_covers_guard_returns() {
        let mut cells = vec![cell(vec![text!("only")]), cell(vec![text!("two")])];
        let spans = [(0usize, 3usize), (4usize, 7usize)];
        absorb_nested_failed_table_sibling_cells("abc def", &mut cells, &spans, 7);
        assert_eq!(cells.len(), 2);

        let mut cells = vec![
            cell(vec![table_element(), text!("[[/hcell]][[/row]]")]),
            cell(vec![text!("two")]),
        ];
        absorb_nested_failed_table_sibling_cells("abc", &mut cells, &spans, 3);
        assert_eq!(cells.len(), 2);

        let mut cells = vec![
            cell(vec![table_element(), text!("[[/cell]][[/row]]")]),
            cell(vec![text!("two")]),
        ];
        let spans = [(0usize, 3usize), (1usize, 3usize)];
        absorb_nested_failed_table_sibling_cells("abc", &mut cells, &spans, 3);
        assert_eq!(cells.len(), 2);

        let spans = [(0usize, 1usize), (2usize, 3usize)];
        absorb_nested_failed_table_sibling_cells("a b", &mut cells, &spans, 3);
        assert_eq!(cells.len(), 2);

        let spans = [(5usize, 1usize), (2usize, 4usize)];
        absorb_nested_failed_table_sibling_cells("a  b", &mut cells, &spans, 4);
        assert_eq!(cells.len(), 2);

        let mut hcell_source = String::from("x[[/hcell]]   [[/row]]");
        let mut cells = vec![
            cell(vec![table_element(), text!("\n[[/hcell]][[/row]]")]),
            cell(vec![text!("two")]),
        ];
        let spans = [(0usize, 11usize), (14usize, 22usize)];
        absorb_nested_failed_table_sibling_cells(&hcell_source, &mut cells, &spans, 22);
        assert_eq!(cells.len(), 1);

        let mut cells = vec![
            cell(vec![table_element(), text!("[[/cell]][[/row]]")]),
            cell(vec![text!("two")]),
        ];
        hcell_source = String::from("abc   [[/row]]");
        let spans = [(0usize, 3usize), (6usize, 14usize)];
        absorb_nested_failed_table_sibling_cells(&hcell_source, &mut cells, &spans, 14);
        assert_eq!(cells.len(), 2);

        let mut cells = vec![
            cell(vec![table_element(), text!("[[/hcell]][[/row]]")]),
            cell(vec![text!("two")]),
        ];
        let mut source = String::from("x[[/hcell]]   [[/row]]");
        let spans = [(0usize, 11usize), (14usize, 22usize)];
        absorb_nested_failed_table_sibling_cells(&source, &mut cells, &spans, 0);
        assert_eq!(cells.len(), 2);

        let mut cells = vec![
            cell(vec![table_element(), text!("[[/cell]][[/row]]")]),
            cell(vec![text!("two")]),
        ];
        source = String::from("x[[/cell]]   xx");
        let spans = [(0usize, 10usize), (13usize, 15usize)];
        absorb_nested_failed_table_sibling_cells(&source, &mut cells, &spans, 15);
        assert_eq!(cells.len(), 2);
    }

    #[test]
    fn cell_paragraph_helpers_cover_centered_and_dissolved_paths() {
        let mut elements = vec![
            paragraph(vec![text!("x")]),
            paragraph(vec![Element::LineBreak]),
        ];
        strip_cell_paragraph_boundaries(&mut elements);
        assert_eq!(elements.len(), 1);

        let mut elements = vec![text!("plain"), centered_paragraph()];
        unwrap_cell_paragraph_before_centered(&mut elements);
        assert_eq!(elements.len(), 2);

        let mut attrs = AttributeMap::new();
        assert!(attrs.insert("class", cow!("lead")));
        let mut elements = vec![
            Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                vec![text!("x")],
                attrs,
            ))),
            centered_paragraph(),
        ];
        unwrap_cell_paragraph_before_centered(&mut elements);
        assert_eq!(elements.len(), 2);

        let mut elements = vec![paragraph(vec![text!("lead")]), centered_paragraph()];
        unwrap_cell_paragraph_before_centered(&mut elements);
        assert_eq!(elements.len(), 3);

        let mut elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Div,
            vec![text!("div")],
            AttributeMap::new(),
        )))];
        unwrap_cell_paragraph_before_dissolved_break(&mut elements);
        assert_eq!(elements.len(), 1);

        let mut elements = vec![paragraph(vec![text!("lead")])];
        unwrap_cell_paragraph_before_dissolved_break(&mut elements);
        assert_eq!(elements, vec![text!("lead"), Element::LineBreak]);

        let cell_value = cell(vec![text!("[[row]][[cell]]")]);
        assert!(demoted_row_split(&cell_value).is_none());

        let cell_value = cell(vec![text!("[[row]][[cell]]x[[/cell]]")]);
        assert!(demoted_row_split(&cell_value).is_none());
    }

    #[test]
    fn borrowed_table_closer_helpers_cover_shape_branches() {
        let mut elements = vec![text!("no table")];
        append_borrowed_table_cell_closer(&mut elements, "[[/cell]]");
        assert_eq!(elements, vec![text!("no table")]);

        let mut elements = vec![table_element(), text!("\ntail")];
        append_borrowed_table_cell_closer(&mut elements, "[[/cell]]");
        assert_eq!(elements.len(), 4);
        assert_eq!(elements.last(), Some(&text!("[[/cell]]")));

        let mut elements = vec![table_element(), paragraph(vec![text!("tail")])];
        append_borrowed_table_cell_closer(&mut elements, "[[/hcell]]");
        assert_eq!(elements.last(), Some(&text!("[[/hcell]]")));
    }

    #[test]
    fn residual_cell_splice_branches() {
        let mut items = vec![ListItem::SubList {
            element: Box::new(text!("not a list")),
        }];
        trim_spliced_li_close_break_items(&mut items);
        assert!(matches!(items[0], ListItem::SubList { .. }));

        with_parser("abc", |parser| {
            let fresh_list =
                list_element(ListType::Bullet, vec![elements_item(vec![text!("x")])]);
            let elements = vec![cell_element(vec![text!("cell")]), fresh_list];
            let result = extract_table_cells(
                parser,
                elements,
                true,
                None,
                false,
                Vec::new(),
                None,
                &[],
                0,
            );
            assert!(result.is_ok());

            let div_list = list_element(
                ListType::Bullet,
                vec![elements_item(vec![text!("head"), block_open()])],
            );
            let elements =
                vec![cell_element(vec![text!("cell")]), div_list, block_close()];
            let result = extract_table_cells(
                parser,
                elements,
                true,
                None,
                false,
                Vec::new(),
                None,
                &[],
                0,
            );
            let (_, _, foster) = result.expect("open div closes without li yield");
            assert!(foster.len() >= 2);
        });

        let mut cells = vec![
            cell(vec![table_element(), text!("[[/cell]][[/row]]")]),
            cell(vec![text!("two")]),
        ];
        let source = String::from("abcx[[/row]]");
        let spans = [(0usize, 3usize), (4usize, 11usize)];
        absorb_nested_failed_table_sibling_cells(&source, &mut cells, &spans, 11);
        assert_eq!(cells.len(), 2);

        let mut cells = vec![
            cell(vec![table_element(), text!("[[/cell]][[/row]]")]),
            cell(vec![text!("two")]),
        ];
        let source = String::from("x[[/cell]]   [[/row]]");
        let spans = [(0usize, 10usize), (13usize, 20usize)];
        absorb_nested_failed_table_sibling_cells(&source, &mut cells, &spans, 21);
        assert_eq!(cells.len(), 1);
        assert!(matches!(
            &cells[0].elements[1],
            Element::Text(text) if text.starts_with("[[/cell]]")
        ));
    }
}
