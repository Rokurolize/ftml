/*
 * parsing/rule/impls/block/blocks/list/scored.rs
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
use crate::parsing::wikidot_scan::SourceCursor;

pub(super) struct WikidotExplicitListScoredGuard<'t>(
    std::rc::Rc<crate::parsing::parser::ParserShared<'t>>,
);

impl<'t> WikidotExplicitListScoredGuard<'t> {
    pub(super) fn push(parser: &Parser<'_, 't>, scored: bool) -> Self {
        crate::parsing::rule::impls::table::push_wikidot_explicit_list_scored(
            parser, scored,
        );
        Self(std::rc::Rc::clone(&parser.shared))
    }
}

impl Drop for WikidotExplicitListScoredGuard<'_> {
    fn drop(&mut self) {
        crate::parsing::rule::impls::table::pop_wikidot_explicit_list_scored(&self.0);
    }
}

pub(super) fn wikidot_current_explicit_list_is_scored(parser: &Parser<'_, '_>) -> bool {
    crate::parsing::rule::impls::table::wikidot_current_explicit_list_is_scored(parser)
}

pub(super) struct WikidotExplicitListUpperGuard<'t>(
    std::rc::Rc<crate::parsing::parser::ParserShared<'t>>,
);

impl<'t> WikidotExplicitListUpperGuard<'t> {
    pub(super) fn push(parser: &Parser<'_, 't>, upper: bool) -> Self {
        parser
            .shared
            .store
            .cursor
            .borrow_mut()
            .wikidot_explicit_list_upper_stack
            .push(upper);
        Self(std::rc::Rc::clone(&parser.shared))
    }
}

impl Drop for WikidotExplicitListUpperGuard<'_> {
    fn drop(&mut self) {
        self.0
            .store
            .cursor
            .borrow_mut()
            .wikidot_explicit_list_upper_stack
            .pop();
    }
}

pub(super) fn wikidot_current_explicit_list_is_upper(parser: &Parser<'_, '_>) -> bool {
    parser
        .shared
        .store
        .cursor
        .borrow()
        .wikidot_explicit_list_upper_stack
        .last()
        .copied()
        .unwrap_or(false)
}

pub(super) fn wikidot_any_enclosing_explicit_list_is_upper(
    parser: &Parser<'_, '_>,
) -> bool {
    parser
        .shared
        .store
        .cursor
        .borrow()
        .wikidot_explicit_list_upper_stack
        .iter()
        .any(|&upper| upper)
}

pub(super) fn wikidot_enclosing_explicit_list_is_upper(parser: &Parser<'_, '_>) -> bool {
    let cursor = parser.shared.store.cursor.borrow();
    let stack = &cursor.wikidot_explicit_list_upper_stack;
    stack.len() > 1
        && stack
            .iter()
            .take(stack.len().saturating_sub(1))
            .any(|&upper| upper)
}

pub(super) fn wikidot_after_scored_close_has_single_nl_prose(after_list: &str) -> bool {
    let rest = after_list.trim_start_matches([' ', '\t']);
    let Some(after_nl) = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))
    else {
        return false;
    };
    let line = after_nl.trim_start_matches([' ', '\t']);
    matches!(line.bytes().next(), Some(b) if !matches!(b, b'\n' | b'\r' | b'[' | b'<'))
}

pub(super) fn collapse_wikidot_scored_div_li_blank_breaks<'t>(
    elements: &mut Vec<Element<'t>>,
    source: &str,
    wrap_last_blank_run: bool,
) {
    let lowered = source.to_ascii_lowercase();
    let body_before_close = lowered
        .rfind("[[/li")
        .map(|index| &source[..index])
        .unwrap_or(source);
    let trimmed_start = body_before_close.trim_start_matches(['\r', '\n']);
    let has_trailing_nl = trimmed_start.ends_with('\n');
    let inner = trimmed_start.trim_end_matches([' ', '\t', '\r', '\n']);
    let bytes = inner.as_bytes();
    let mut break_kinds: Vec<bool> = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            i += 1;
            let mut is_blank = false;
            loop {
                let mut j = i;
                while j < bytes.len() && matches!(bytes[j], b' ' | b'\t' | b'\r') {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'\n' {
                    is_blank = true;
                    i = j + 1;
                } else {
                    break;
                }
            }
            break_kinds.push(is_blank);
        } else {
            i += 1;
        }
    }
    if !break_kinds.iter().any(|&is_blank| is_blank) {
        return;
    }
    let trailing_lb_index =
        if has_trailing_nl && matches!(elements.last(), Some(Element::LineBreak)) {
            Some(elements.len() - 1)
        } else {
            None
        };
    let interior_lbs = elements
        .iter()
        .enumerate()
        .filter(|&(idx, el)| {
            Some(idx) != trailing_lb_index && matches!(el, Element::LineBreak)
        })
        .count();
    if interior_lbs != break_kinds.len() {
        let has_simple_table = elements.iter().any(
            |el| matches!(el, Element::Table(t) if t.table_type == TableType::Simple),
        );
        if !has_simple_table {
            return;
        }
        let mut out = Vec::with_capacity(elements.len());
        let mut iter = std::mem::take(elements).into_iter().peekable();
        let mut prev_was_simple_table = false;
        while let Some(el) = iter.next() {
            if matches!(el, Element::LineBreak)
                && matches!(iter.peek(), Some(Element::Table(t)) if t.table_type == TableType::Simple)
            {
                continue;
            }
            match el {
                Element::Container(container)
                    if prev_was_simple_table
                        && container.ctype() == ContainerType::Paragraph =>
                {
                    out.extend(Vec::from(*container));
                    prev_was_simple_table = false;
                }
                other => {
                    prev_was_simple_table = matches!(&other, Element::Table(t) if t.table_type == TableType::Simple);
                    out.push(other);
                }
            }
        }
        *elements = out;
        return;
    }
    let last_blank_lb_ordinal = if wrap_last_blank_run {
        break_kinds.iter().rposition(|&is_blank| is_blank)
    } else {
        None
    };
    let mut lb_idx = 0usize;
    let mut out = Vec::with_capacity(elements.len());
    let mut split_pos = None;
    for (idx, el) in elements.drain(..).enumerate() {
        if Some(idx) != trailing_lb_index && matches!(el, Element::LineBreak) {
            let cur = lb_idx;
            let is_blank = break_kinds[cur];
            lb_idx += 1;
            if is_blank {
                if Some(cur) == last_blank_lb_ordinal {
                    split_pos = Some(out.len());
                }
                continue;
            }
        }
        out.push(el);
    }
    if let Some(pos) = split_pos
        && pos < out.len()
        && out[pos..].iter().all(Element::paragraph_safe)
        && out[pos..].iter().any(|el| !el.is_whitespace())
    {
        let tail = out.split_off(pos);
        out.push(Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            tail,
            AttributeMap::new(),
        ))));
    }
    *elements = out;
}

pub(super) fn wrap_wikidot_malformed_scored_items(
    elements: &mut Vec<Element<'_>>,
    content_follows: bool,
) {
    let mut lines = vec![Vec::new()];
    for element in std::mem::take(elements) {
        if element == Element::LineBreak {
            lines.push(Vec::new());
        } else {
            lines.last_mut().unwrap().push(element);
        }
    }
    let line_text = |line: &[Element]| {
        line.iter()
            .filter_map(|element| match element {
                Element::Text(text) => Some(text.as_ref()),
                _ => None,
            })
            .collect::<String>()
    };
    if line_text(&lines[0]) != "[[li_]]" {
        *elements = join_lines(lines);
        return;
    }
    let Some(paragraph_start) = lines
        .iter()
        .enumerate()
        .skip(1)
        .find_map(|(index, line)| (line_text(line) == "[[li_]]").then_some(index))
    else {
        *elements = join_lines(lines);
        return;
    };

    let paragraph_lines = lines.split_off(paragraph_start);
    *elements = join_lines(lines);
    for line in paragraph_lines {
        if line.is_empty() {
            continue;
        }
        if line
            .iter()
            .all(|element| matches!(element, Element::Text(_)))
            && line_text(&line) == "[[/li]]"
            && !content_follows
        {
            elements.extend(line);
            continue;
        }
        let paragraph =
            Container::new(ContainerType::Paragraph, line, AttributeMap::new());
        elements.push(Element::Container(Box::new(paragraph)));
    }
}

fn wikidot_defline_groups(list_source: &str) -> Vec<usize> {
    let mut groups = Vec::new();
    let mut current = 0usize;
    for line in list_source.split('\n') {
        let trimmed = line.trim_matches([' ', '\t', '\r']);
        if trimmed.is_empty() {
            if current > 0 {
                groups.push(current);
                current = 0;
            }
        } else if trimmed.starts_with(':') && trimmed.contains(" : ") {
            current += 1;
        }
    }
    if current > 0 {
        groups.push(current);
    }
    groups
}

pub(crate) fn wikidot_li_body_crosses_deflist(body: &str) -> bool {
    let mut rest = body;
    while let Some(nl) = rest.find('\n') {
        if !rest[..nl].trim_matches([' ', '\t', '\r']).is_empty() {
            break;
        }
        rest = &rest[nl + 1..];
    }
    let mut pos = 0usize;
    while let Some(nl) = rest[pos..].find('\n').map(|rel| pos + rel) {
        let line = rest[pos..nl].trim_end_matches('\r');
        let break_marker = line
            .strip_suffix('_')
            .is_some_and(|head| head.ends_with([' ', '\t']));
        if !break_marker {
            let after = &rest[nl + 1..];
            if after.is_empty() {
                return true;
            }
            if after.as_bytes()[0] != b'\n' && !after.starts_with(": ") {
                return true;
            }
        }
        pos = nl + 1;
    }
    false
}

fn wikidot_tag_boundary(bytes: &[u8], pos: usize) -> bool {
    matches!(
        bytes.get(pos),
        Some(b']' | b' ' | b'\t' | b'\r' | b'\n' | b'_')
    )
}

fn wikidot_collect_top_li_bodies(list_source: &str) -> Vec<&str> {
    let mut bodies = Vec::new();
    let Some(open_end) = list_source.find("]]").map(|idx| idx + 2) else {
        return bodies;
    };
    let lower = list_source.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut pos = open_end;
    let mut list_depth = 0usize;
    let mut li_body_start: Option<usize> = None;
    while let Some(rel) = lower[pos..].find("[[") {
        let start = pos + rel;
        let rest = &lower[start..];
        if rest.starts_with("[[/ul]]") || rest.starts_with("[[/ol]]") {
            if list_depth == 0 {
                break;
            }
            list_depth -= 1;
            pos = start + 7;
        } else if (rest.starts_with("[[ul") || rest.starts_with("[[ol"))
            && wikidot_tag_boundary(bytes, start + 4)
        {
            list_depth += 1;
            pos = start + 4;
        } else if list_depth == 0
            && rest.starts_with("[[li")
            && wikidot_tag_boundary(bytes, start + 4)
        {
            if let Some(head_end) = rest.find("]]").map(|idx| start + idx + 2) {
                if li_body_start.is_none() {
                    li_body_start = Some(head_end);
                }
                pos = head_end;
            } else {
                break;
            }
        } else if list_depth == 0 && rest.starts_with("[[/li]]") {
            if let Some(body_start) = li_body_start.take() {
                bodies.push(&list_source[body_start..start]);
            }
            pos = start + 7;
        } else {
            pos = start + 2;
        }
    }
    bodies
}

fn wikidot_li_body_ends_on_defline(body: &str) -> bool {
    let last_line = body.rsplit('\n').next().unwrap_or("");
    let trimmed = last_line.trim_matches([' ', '\t', '\r']);
    trimmed.starts_with(':') && trimmed.contains(" : ")
}

pub(super) fn neutralize_wikidot_scored_block_boundary_deflist<'t>(
    items: &mut [ListItem<'t>],
    list_source: &str,
    after_close: &str,
) {
    let after_is_padding = after_close
        .bytes()
        .all(|byte| matches!(byte, b'\n' | b'\r'));
    let (subsequent_li, subsequent_li_crossed) = {
        let mut line_start = 0usize;
        let mut last_defline_end = None;
        for line in list_source.split_inclusive('\n') {
            let body = line.strip_suffix('\n').unwrap_or(line);
            let trimmed = body.trim_start_matches([' ', '\t']);
            if trimmed.starts_with(':') && trimmed.contains(" : ") {
                last_defline_end = Some(line_start + line.len());
            }
            line_start += line.len();
        }
        let Some(rest_start) = last_defline_end else {
            return;
        };
        let rest = &list_source[rest_start..];
        let lower = rest.to_ascii_lowercase();
        let mut found = false;
        let mut crossed = false;
        let mut from = 0usize;
        while let Some(rel) = lower[from..].find("[[li") {
            let start = from + rel + 4;
            if matches!(
                lower.as_bytes().get(start),
                Some(b']' | b' ' | b'\t' | b'_')
            ) {
                found = true;
                crossed = lower[start..]
                    .find("]]")
                    .map(|head_end_rel| {
                        let body_start = start + head_end_rel + 2;
                        let body_end = lower[body_start..]
                            .find("[[/li]]")
                            .map(|rel| body_start + rel)
                            .unwrap_or(lower.len());
                        wikidot_li_body_crosses_deflist(&rest[body_start..body_end])
                    })
                    .unwrap_or(false);
                break;
            }
            from = start;
        }
        (found, crossed)
    };
    let should_neutralize =
        after_is_padding || (subsequent_li && after_close.trim().is_empty());
    if !should_neutralize {
        return;
    }
    let explicit_bodies = wikidot_collect_top_li_bodies(list_source);
    let explicit_item_count = items
        .iter()
        .filter(|item| {
            matches!(
                item,
                ListItem::Elements { attributes, .. }
                    if !attributes
                        .get()
                        .get("style")
                        .is_some_and(|style| style.starts_with("list-style: none"))
            )
        })
        .count();
    let explicit_aligned = explicit_bodies.len() == explicit_item_count;
    let mut next_explicit_idx = 0usize;
    for item in items.iter_mut() {
        let ListItem::Elements {
            elements,
            attributes,
        } = item
        else {
            continue;
        };
        let loose_none_item = attributes
            .get()
            .get("style")
            .is_some_and(|style| style.starts_with("list-style: none"));
        let explicit_idx = if loose_none_item {
            None
        } else {
            let idx = next_explicit_idx;
            next_explicit_idx += 1;
            Some(idx)
        };
        let trailing_idx = elements.iter().rposition(|el| !el.is_whitespace());
        let Some(dl_idx) = trailing_idx else {
            continue;
        };
        if !matches!(elements[dl_idx], Element::DefinitionList(_)) {
            continue;
        }
        let preceded_by_block = elements[..dl_idx]
            .iter()
            .rev()
            .find(|el| !el.is_whitespace())
            .is_some_and(|el| {
                matches!(&el, Element::List { .. })
                    || matches!(
                        &el,
                        Element::Container(c) if c.ctype() == ContainerType::Blockquote
                    )
            });
        let boundary_item = loose_none_item || preceded_by_block;
        let unterminated_explicit_item = !boundary_item
            && after_is_padding
            && explicit_aligned
            && explicit_idx.is_some_and(|idx| {
                wikidot_li_body_ends_on_defline(explicit_bodies[idx])
                    && !explicit_bodies[idx + 1..]
                        .iter()
                        .any(|body| wikidot_li_body_crosses_deflist(body))
            });
        if !boundary_item && !unterminated_explicit_item {
            continue;
        }
        if boundary_item && subsequent_li_crossed {
            continue;
        }
        let def_groups = if boundary_item {
            wikidot_defline_groups(list_source)
        } else {
            Vec::new()
        };
        let mut out = Vec::with_capacity(elements.len() + 4);
        for (idx, el) in elements.drain(..).enumerate() {
            if idx == dl_idx
                && let Element::DefinitionList(dl_items) = el
            {
                let grouped = def_groups.len() >= 2
                    && def_groups.iter().sum::<usize>() == dl_items.len();
                if grouped {
                    let mut items_iter = dl_items.into_iter();
                    for (group_index, group_len) in def_groups.iter().enumerate() {
                        let mut group_elements = Vec::new();
                        for i in 0..*group_len {
                            let dl_item =
                                items_iter.next().expect("grouped deflist item");
                            if i > 0 {
                                group_elements.push(Element::LineBreak);
                            }
                            group_elements.push(text!(": "));
                            group_elements.extend(dl_item.key_elements);
                            group_elements.push(text!(" : "));
                            group_elements.extend(dl_item.value_elements);
                        }
                        if group_index + 1 < def_groups.len() {
                            out.push(Element::Container(Box::new(Container::new(
                                ContainerType::Paragraph,
                                group_elements,
                                AttributeMap::new(),
                            ))));
                        } else {
                            out.extend(group_elements);
                        }
                    }
                } else {
                    for (i, dl_item) in dl_items.into_iter().enumerate() {
                        if i > 0 {
                            out.push(Element::LineBreak);
                        }
                        out.push(text!(": "));
                        out.extend(dl_item.key_elements);
                        out.push(text!(" : "));
                        out.extend(dl_item.value_elements);
                    }
                }
                continue;
            }
            out.push(el);
        }
        **elements = out;
    }
}

pub(super) fn wikidot_li_after_table_line_para(elements: &[Element<'_>]) -> bool {
    let Some(Element::Container(last)) = elements.last() else {
        return false;
    };
    if last.ctype() != ContainerType::Paragraph {
        return false;
    }
    if !matches!(
        last.elements().last(),
        Some(Element::LineBreak | Element::LineBreaks(_))
    ) {
        return false;
    }
    let before_last = elements
        .len()
        .checked_sub(2)
        .and_then(|index| elements.get(index));
    matches!(
        before_last,
        Some(Element::Table(table)) if table.table_type == TableType::Simple
    )
}

pub(super) fn unwrap_wikidot_scored_li_paragraphs<'t>(elements: &mut Vec<Element<'t>>) {
    if let Some(Element::Container(container)) = elements.last()
        && container.ctype() == ContainerType::Paragraph
        && let Some(Element::Container(container)) = elements.pop()
    {
        let mut tail = Vec::from(*container);
        neutralize_wikidot_unmatched_double_dash(elements);
        neutralize_wikidot_unmatched_double_dash(&mut tail);
        elements.extend(tail);
    }
}

pub(super) fn wikidot_after_scored_close_has_blank_pipe(after: &str) -> bool {
    let trimmed = after.trim_start_matches([' ', '\t']);
    let Some(rest) = trimmed
        .strip_prefix("\r\n")
        .or_else(|| trimmed.strip_prefix('\n'))
    else {
        return false;
    };
    let mut saw_blank = false;
    for line in rest.split('\n') {
        let trimmed_line = line.trim_matches([' ', '\t', '\r']);
        if trimmed_line.is_empty() {
            saw_blank = true;
        } else {
            return saw_blank && trimmed_line.starts_with("||");
        }
    }
    false
}

pub(super) fn strip_wikidot_break_before_scored_nested_list(
    elements: &mut Vec<Element<'_>>,
    source: &str,
) {
    if !elements.iter().any(|element| {
        matches!(
            element,
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        )
    }) {
        return;
    }
    let scored_flags = wikidot_top_level_nested_list_scored_flags(source);
    if !scored_flags.iter().any(|&(scored, _)| scored) {
        return;
    }
    let mut list_index = 0usize;
    let mut index = 0usize;
    while index < elements.len() {
        if matches!(
            elements[index],
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        ) {
            let is_scored = scored_flags
                .get(list_index)
                .map(|&(scored, _)| scored)
                .unwrap_or(false);
            list_index += 1;
            if is_scored && index > 0 && elements[index - 1] == Element::LineBreak {
                elements.remove(index - 1);
                continue;
            }
        }
        index += 1;
    }
}

pub(super) fn reconcile_wikidot_nested_scored_literal_li_close<'t>(
    elements: &mut Vec<Element<'t>>,
    closed_by_li: bool,
    source: &str,
    enclosing_scored: bool,
) {
    let surplus_close = wikidot_nested_list_has_surplus_li_close(source);
    let mut stripped_surplus = false;
    for element in elements.iter_mut() {
        if let Element::List {
            wikidot_explicit_block: true,
            items,
            ..
        } = element
        {
            for item in items.iter_mut() {
                if let ListItem::Elements {
                    elements: item_elements,
                    ..
                } = item
                {
                    if has_literal_li_close_text(item_elements) {
                        if enclosing_scored && surplus_close {
                            strip_wikidot_blank_breaks_in_literal_li_prefix(
                                source,
                                item_elements,
                            );
                        }
                        if strip_first_literal_li_close(item_elements) && surplus_close {
                            stripped_surplus = true;
                        }
                        break;
                    } else if !surplus_close {
                        let mut stripped_in_para = false;
                        for child in item_elements.iter_mut() {
                            if let Element::Container(container) = child
                                && container.ctype() == ContainerType::Paragraph
                                && has_literal_li_close_text(container.elements())
                                && strip_first_literal_li_close(container.elements_mut())
                            {
                                stripped_in_para = true;
                                break;
                            }
                        }
                        if stripped_in_para {
                            break;
                        }
                    }
                }
            }
        }
    }
    if stripped_surplus && closed_by_li {
        if let Some(Element::Container(container)) = elements.last_mut()
            && container.ctype() == ContainerType::Blockquote
        {
            container
                .elements_mut()
                .push(Element::Text(Cow::Borrowed("[[/li]]")));
        } else {
            elements.push(Element::Text(Cow::Borrowed("[[/li]]")));
        }
    }
}

pub(super) fn wikidot_after_scored_close_is_divalign_or_blank_list(after: &str) -> bool {
    let trimmed = after.trim_start_matches([' ', '\t']);
    let Some(after_first_nl) = trimmed
        .strip_prefix("\r\n")
        .or_else(|| trimmed.strip_prefix('\n'))
    else {
        return false;
    };
    let line = after_first_nl.trim_start_matches([' ', '\t']);
    if line.starts_with("[[=]]")
        || line.starts_with("[[>]]")
        || line.starts_with("[[<]]")
        || line.starts_with("[[==]]")
    {
        return true;
    }
    let Some(after_blank) = line
        .strip_prefix("\r\n")
        .or_else(|| line.strip_prefix('\n'))
    else {
        return false;
    };
    let next = after_blank.trim_start_matches([' ', '\t', '\r', '\n']);
    let cursor = SourceCursor::from_start(next);
    cursor.starts_with_ci("[[ul") || cursor.starts_with_ci("[[ol")
}

pub(super) fn wikidot_top_level_nested_list_scored_flags(
    source: &str,
) -> Vec<(bool, bool)> {
    let bytes = source.as_bytes();
    let mut flags: Vec<(bool, bool)> = Vec::new();
    let mut depth = 0usize;
    let mut top_open_start: Option<usize> = None;
    let mut pos = 0usize;
    while let Some(rel) = source[pos..].find("[[") {
        let open = pos + rel;
        if open + 4 >= bytes.len() {
            break;
        }
        let mut cursor = open + 2;
        let is_close = bytes.get(cursor) == Some(&b'/');
        if is_close {
            cursor += 1;
        }
        let name_start = cursor;
        while bytes
            .get(cursor)
            .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_')
        {
            cursor += 1;
        }
        let raw_name = &source[name_start..cursor];
        let (base, scored) = match raw_name.strip_suffix('_') {
            Some(stripped) => (stripped, true),
            None => (raw_name, false),
        };
        let boundary_ok = bytes
            .get(cursor)
            .is_some_and(|byte| matches!(byte, b']' | b' ' | b'\t' | b'\n' | b'\r'));
        if boundary_ok
            && (base.eq_ignore_ascii_case("ul") || base.eq_ignore_ascii_case("ol"))
        {
            if is_close {
                if depth == 1
                    && let Some(start) = top_open_start.take()
                    && let Some(last) = flags.last_mut()
                {
                    last.1 = wikidot_nested_list_body_has_blank_li(&source[start..open]);
                }
                depth = depth.saturating_sub(1);
            } else {
                if depth == 0 {
                    flags.push((scored, false));
                    top_open_start = Some(cursor);
                }
                depth += 1;
            }
            pos = cursor;
        } else {
            pos = open + 1;
        }
    }
    flags
}

pub(super) fn wikidot_wrap_scored_blank_runs<'t>(
    source: &str,
    pending: &mut Vec<Element<'t>>,
) {
    if !pending.iter().all(Element::paragraph_safe) {
        return;
    }
    let mut runs: Vec<Vec<Element<'t>>> = Vec::new();
    let mut current: Vec<Element<'t>> = Vec::new();
    for element in std::mem::take(pending) {
        if !current.is_empty()
            && !matches!(element, Element::LineBreak | Element::LineBreaks(_))
            && element_source_offset(source, &element)
                .is_some_and(|start| wikidot_blank_line_before(source, start))
        {
            while current.last().is_some_and(|el| {
                matches!(el, Element::LineBreak | Element::LineBreaks(_))
            }) {
                current.pop();
            }
            if !current.is_empty() {
                runs.push(std::mem::take(&mut current));
            }
        }
        current.push(element);
    }
    if !current.is_empty() {
        runs.push(current);
    }
    if runs.len() <= 1 {
        *pending = runs.into_iter().flatten().collect();
        return;
    }
    let mut combined = Vec::new();
    for (index, mut run) in runs.into_iter().enumerate() {
        if index == 0 {
            trim_trailing_horizontal_ws(&mut run);
            wikidot_push_bare_mid_run(&mut combined, &mut run);
        } else {
            push_wikidot_mid_list_paragraph(&mut combined, &mut run);
        }
    }
    *pending = combined;
}

pub(super) fn wikidot_after_scored_close_has_trailing_prose(after: &str) -> bool {
    wikidot_after_scored_close_has_trailing_prose_inner(after)
}

pub(super) fn wikidot_after_scored_close_has_blank_line_prose(after: &str) -> bool {
    let rest = after.trim_start_matches([' ', '\t']);
    let Some(rest) = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))
    else {
        return false;
    };
    if !wikidot_has_blank_line_then_content(after) {
        return false;
    }
    let mut offset = 0usize;
    for line in rest.split('\n') {
        let line_end = offset + line.len();
        let after_line = rest.get(line_end..).unwrap_or("");
        offset = line_end + 1;
        let trimmed = line.trim_matches([' ', '\t', '\r']);
        if !trimmed.is_empty() {
            let lower = trimmed.to_ascii_lowercase();
            if lower.starts_with("[[table]")
                || lower.starts_with("[[table ")
                || lower.starts_with("[[blockquote]")
                || lower.starts_with("[[blockquote ")
            {
                return true;
            }
            if (lower.starts_with("[[ul]")
                || lower.starts_with("[[ul_")
                || lower.starts_with("[[ol]")
                || lower.starts_with("[[ol_"))
                && (after_line.contains("\n\n") || after_line.contains("\r\n\r\n"))
            {
                return true;
            }
            return !trimmed.starts_with('>')
                && !trimmed.starts_with('*')
                && !trimmed.starts_with('#')
                && !trimmed.starts_with("||")
                && !trimmed.starts_with("[[")
                && !trimmed.starts_with('+')
                && !trimmed.starts_with("----")
                && (!trimmed.starts_with(':') || trimmed.contains(" : "));
        }
    }
    false
}

pub(super) fn wikidot_after_scored_close_has_trailing_prose_inner(after: &str) -> bool {
    let mut rest = after;
    loop {
        let trimmed = rest.trim_start_matches([' ', '\t']);
        let (had_nl, candidate) = if let Some(after_nl) = trimmed
            .strip_prefix("\r\n")
            .or_else(|| trimmed.strip_prefix('\n'))
        {
            (true, after_nl.trim_start_matches([' ', '\t']))
        } else {
            (false, trimmed)
        };
        if candidate.is_empty() || candidate.starts_with(['\r', '\n']) {
            return false;
        }
        let lower = candidate.get(..7).unwrap_or(candidate).to_ascii_lowercase();
        if lower.starts_with("[[/li]]")
            || lower.starts_with("[[/ul]]")
            || lower.starts_with("[[/ol]]")
        {
            rest = &candidate[7..];
            continue;
        }
        return had_nl
            && !candidate.starts_with(['[', '<'])
            && !candidate.starts_with("----");
    }
}

pub(super) fn restore_wikidot_scored_list_literal_pipe_breaks(
    source: &str,
    elements: &mut Vec<Element<'_>>,
) {
    let original = std::mem::take(elements);
    for element in original {
        if matches!(element, Element::LineBreak)
            && matches!(elements.last(), Some(Element::Table(_)))
        {
            continue;
        }
        let needs_break = !elements.is_empty()
            && !matches!(
                elements.last(),
                Some(Element::LineBreak | Element::LineBreaks(_))
            )
            && matches!(&element, Element::Text(text) if text.starts_with("||"))
            && element_source_offset(source, &element).is_some_and(|offset| {
                offset > 0
                    && source.as_bytes()[offset - 1] == b'\n'
                    && !wikidot_blank_line_before(source, offset)
            });
        if needs_break {
            elements.push(Element::LineBreak);
        }
        elements.push(element);
    }
}

pub(super) fn wikidot_li_head_paired_ignoring_scored<'r, 't>(
    parser: &Parser<'r, 't>,
    opener_start: usize,
) -> bool {
    if !parser.has_body_end_block(&BLOCK_LI) {
        return false;
    }
    let source = parser.full_text().inner();
    let bytes = source.as_bytes();
    // Locate the enclosing explicit list opener (`[[ul...]]` / `[[ol...]]`).
    let mut scan = 0usize;
    let mut list_stack: Vec<usize> = Vec::new();
    let mut saw_scored_li = false;
    while scan < opener_start {
        if bytes.get(scan..scan + 2) == Some(b"[[".as_slice())
            && let Some(rel_end) = source[scan + 2..].find("]]")
        {
            let inner = &source[scan + 2..scan + 2 + rel_end];
            let word = inner.split_whitespace().next().unwrap_or("");
            let closing = word.starts_with('/');
            let raw_name = word.trim_start_matches('/');
            let base = raw_name.trim_end_matches('_');
            let is_scored = raw_name.ends_with('_');
            if base.eq_ignore_ascii_case("ul") || base.eq_ignore_ascii_case("ol") {
                if closing {
                    list_stack.pop();
                } else {
                    list_stack.push(scan + 2 + rel_end + 2);
                }
            } else if !closing
                && is_scored
                && base.eq_ignore_ascii_case("li")
                && !list_stack.is_empty()
            {
                saw_scored_li = true;
            }
            scan += 2 + rel_end + 2;
            continue;
        }
        scan += 1;
    }
    let Some(body_start) = list_stack.pop() else {
        return false;
    };
    let mut depth = 0usize;
    let mut queue = std::collections::VecDeque::new();
    let mut pos = body_start;
    while pos < bytes.len() {
        if bytes.get(pos..pos + 2) == Some(b"[[".as_slice())
            && let Some(rel_end) = source[pos + 2..].find("]]")
        {
            let inner = &source[pos + 2..pos + 2 + rel_end];
            let word = inner.split_whitespace().next().unwrap_or("");
            let closing = word.starts_with('/');
            let raw_name = word.trim_start_matches('/');
            let base = raw_name.trim_end_matches('_');
            let is_scored = raw_name.ends_with('_');
            if base.eq_ignore_ascii_case("ul") || base.eq_ignore_ascii_case("ol") {
                if closing {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                } else {
                    depth += 1;
                }
            } else if depth == 0 && base.eq_ignore_ascii_case("li") {
                if closing {
                    if let Some(head) = queue.pop_front()
                        && head == opener_start
                    {
                        return saw_scored_li;
                    }
                } else if is_scored {
                    saw_scored_li = true;
                } else {
                    queue.push_back(pos);
                }
            }
            pos += 2 + rel_end + 2;
            continue;
        }
        pos += 1;
    }
    false
}

/// Whether the trailing text run of an assembled item (the text
/// elements after the last non-text element, ignoring a final line
/// break) is an unformed scored block head line: literal text
/// starting with `[[<name>_`, as a single-line `[[div_ ...]]` inside
/// an item renders on live.
pub(super) fn wikidot_li_trailing_text_is_unformed_scored_head(
    elements: &[Element],
) -> bool {
    let mut run = String::new();
    for element in elements.iter().rev() {
        match element {
            Element::LineBreak | Element::LineBreaks(_) if run.is_empty() => {}
            Element::Partial(crate::tree::PartialElement::WikidotBlockClose(
                crate::tree::WikidotBlockCloseKind::Div { scored: true, .. },
            )) if run.is_empty() => {}
            Element::Text(text) => run.insert_str(0, text),
            _ => break,
        }
    }
    let Some(rest) = run.strip_prefix("[[") else {
        return false;
    };
    let name_len = rest
        .bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
        .count();
    name_len > 0 && rest.as_bytes().get(name_len) == Some(&b'_')
}

pub(super) fn wikidot_after_scored_close_has_footnote_blank_content(
    after_close: &str,
) -> bool {
    let rest = after_close.trim_start_matches([' ', '\t']);
    let Some(rest) = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))
    else {
        return false;
    };
    if !wikidot_has_blank_line_then_content(after_close) {
        return false;
    }
    let mut offset = 0usize;
    for line in rest.split('\n') {
        let trimmed = line.trim_matches([' ', '\t', '\r']);
        if !trimmed.is_empty() {
            if trimmed
                .get(..13)
                .is_some_and(|p| p.eq_ignore_ascii_case("[[/footnote]]"))
            {
                return false;
            }
            let from_line = &rest[offset..];
            let lower = from_line.to_ascii_lowercase();
            let line_end = lower.find('\n').unwrap_or(lower.len());
            if let Some(open_rel) =
                super::parse::wikidot_list_opener_offset(&lower[..line_end])
            {
                return match super::parse::wikidot_skip_explicit_list(from_line, open_rel)
                {
                    Some(end) => {
                        wikidot_footnote_blank_content_after_list(&from_line[end..])
                    }
                    None => true,
                };
            }
            return true;
        }
        offset += line.len() + 1;
    }
    false
}

fn wikidot_footnote_blank_content_after_list(tail: &str) -> bool {
    let mut rest = tail;
    loop {
        let line_end = rest.find('\n').unwrap_or(rest.len());
        let line = &rest[..line_end];
        let trimmed = line.trim_matches([' ', '\t', '\r']);
        let exhausted = trimmed.is_empty() && line_end == rest.len();
        if exhausted
            || trimmed
                .get(..13)
                .is_some_and(|p| p.eq_ignore_ascii_case("[[/footnote]]"))
        {
            return false;
        }
        if trimmed.is_empty() {
            rest = &rest[line_end + 1..];
            continue;
        }
        let lower = rest.to_ascii_lowercase();
        if let Some(open_rel) =
            super::parse::wikidot_list_opener_offset(&lower[..line_end])
        {
            match super::parse::wikidot_skip_explicit_list(rest, open_rel) {
                Some(end) => {
                    rest = &rest[end..];
                    continue;
                }
                None => return true,
            }
        }
        return true;
    }
}

pub(super) fn wikidot_after_scored_close_has_space_blank_content(
    after_close: &str,
) -> bool {
    let trimmed_ws = after_close.trim_start_matches([' ', '\t']);
    if trimmed_ws.len() == after_close.len() {
        return false;
    }
    let Some(rest) = trimmed_ws
        .strip_prefix("\r\n")
        .or_else(|| trimmed_ws.strip_prefix('\n'))
    else {
        return false;
    };
    let mut saw_blank = false;
    for line in rest.split('\n') {
        let trimmed = line.trim_matches([' ', '\t', '\r']);
        if trimmed.is_empty() {
            saw_blank = true;
        } else {
            return saw_blank;
        }
    }
    false
}

pub(super) fn wikidot_after_scored_close_has_space_single_nl_content(
    after_close: &str,
) -> bool {
    let trimmed_ws = after_close.trim_start_matches([' ', '\t']);
    if trimmed_ws.len() == after_close.len() {
        return false;
    }
    let Some(rest) = trimmed_ws
        .strip_prefix("\r\n")
        .or_else(|| trimmed_ws.strip_prefix('\n'))
    else {
        return false;
    };
    let next_line = rest.split('\n').next().unwrap_or("");
    !next_line.trim_matches([' ', '\t', '\r']).is_empty()
}

pub(super) fn wikidot_scored_li_has_trailing_space_blank_after_list_close(
    remainder: &str,
) -> bool {
    let lower = remainder.to_ascii_lowercase();
    let ul_close = lower.find("[[/ul]]");
    let ol_close = lower.find("[[/ol]]");
    let close_pos = match (ul_close, ol_close) {
        (Some(a), Some(b)) => a.min(b),
        (Some(a), None) | (None, Some(a)) => a,
        (None, None) => return false,
    };
    let before_close = &lower[..close_pos];
    if before_close.contains("[[ul") || before_close.contains("[[ol") {
        return false;
    }
    for (pos, _) in before_close.match_indices("[[li") {
        let next = before_close.as_bytes().get(pos + 4).copied();
        if !matches!(next, Some(b'_') | Some(b'a'..=b'z') | Some(b'0'..=b'9')) {
            return false;
        }
    }
    let after_close = &remainder[close_pos + 7..];
    wikidot_after_scored_close_has_space_blank_content(after_close)
}

pub(super) fn wikidot_scored_li_crosses_list_close(
    source: &str,
    body_start: usize,
    li_close: usize,
) -> bool {
    let Some(slice) = source.get(body_start..li_close) else {
        return false;
    };
    let bytes = slice.as_bytes();
    let mut scan = 0usize;
    let mut depth = 0usize;
    while scan + 2 <= bytes.len() {
        if bytes[scan] == b'['
            && bytes[scan + 1] == b'['
            && let Some(rel_end) = slice[scan + 2..].find("]]")
        {
            let inner = &slice[scan + 2..scan + 2 + rel_end];
            let word = inner.split_whitespace().next().unwrap_or("");
            let closing = word.starts_with('/');
            let base = word.trim_start_matches('/').trim_end_matches('_');
            if base.eq_ignore_ascii_case("ul") || base.eq_ignore_ascii_case("ol") {
                if closing {
                    if depth == 0 {
                        return true;
                    }
                    depth -= 1;
                } else {
                    depth += 1;
                }
            }
            scan += 2 + rel_end + 2;
            continue;
        }
        scan += 1;
    }
    false
}

fn wikidot_line_is_only_table_closes(line: &str) -> bool {
    let mut rest = line;
    let mut saw_close = false;
    while !rest.is_empty() {
        let Some((inner, end)) = rest
            .strip_prefix("[[/")
            .and_then(|inner| inner.find("]]").map(|end| (inner, end)))
        else {
            return false;
        };
        let name = &inner[..end];
        if !matches!(
            name.to_ascii_lowercase().as_str(),
            "cell" | "hcell" | "row" | "table"
        ) {
            return false;
        }
        saw_close = true;
        rest = &inner[end + 2..];
    }
    saw_close
}

pub(super) fn wikidot_after_scored_close_skip_enclosing_closes(after: &str) -> &str {
    let mut rest = after;
    loop {
        let after_ws = rest.trim_start_matches([' ', '\t']);
        let Some(after_nl) = after_ws
            .strip_prefix("\r\n")
            .or_else(|| after_ws.strip_prefix('\n'))
        else {
            return rest;
        };
        let raw_line = after_nl.split('\n').next().unwrap_or("");
        let line = raw_line.trim_matches([' ', '\t', '\r']);
        if line.is_empty() || !wikidot_line_is_only_table_closes(line) {
            return rest;
        }
        rest = &after_nl[raw_line.len()..];
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_wikidot_scored_trailing_unwrap(
    parser: &Parser<'_, '_>,
    list_end: usize,
    wikidot: bool,
    flag_score: bool,
    scored_trailing_space_blank: bool,
    preserved_math_tail_paragraph: bool,
    loose_tail_merged: bool,
    never_close_unclosed: bool,
    nested: bool,
    items: &mut Vec<ListItem<'_>>,
    partial_item_indices: &[usize],
    _top_li_leading_nl_flags: &[bool],
) {
    let after_close = parser.full_text().inner().get(list_end..).unwrap_or("");
    let follower = wikidot_after_scored_close_skip_enclosing_closes(after_close);
    let scored_trailing_prose = wikidot
        && flag_score
        && !parser.in_wikidot_span_body()
        && !parser.in_wikidot_size_body()
        && wikidot_after_scored_close_has_trailing_prose(follower);
    let scored_trailing_pipe_blank = wikidot
        && flag_score
        && !parser.in_wikidot_span_body()
        && !parser.in_wikidot_size_body()
        && wikidot_after_scored_close_has_blank_pipe(follower);
    let scored_trailing_footnote_blank = wikidot
        && flag_score
        && parser.in_footnote()
        && !parser.in_wikidot_span_body()
        && !parser.in_wikidot_size_body()
        && wikidot_after_scored_close_has_footnote_blank_content(follower);
    let scored_trailing_blank_prose = wikidot
        && flag_score
        && !parser.in_wikidot_span_body()
        && !parser.in_wikidot_size_body()
        && wikidot_after_scored_close_has_blank_line_prose(follower);
    let scored_trailing_inline_prose = wikidot
        && flag_score
        && super::parse::wikidot_after_close_has_inline_prose(follower);
    if wikidot
        && flag_score
        && !scored_trailing_space_blank
        && !scored_trailing_prose
        && !scored_trailing_pipe_blank
        && !scored_trailing_footnote_blank
        && !scored_trailing_inline_prose
        && !preserved_math_tail_paragraph
        && !loose_tail_merged
        && !parser.in_wikidot_advanced_table_cell_body()
        && !parser.in_wikidot_span_body()
        && !parser.in_wikidot_scored_span_body()
        && !parser.in_wikidot_size_body()
        && !super::parse::wikidot_in_alignment_body(parser)
        && !super::parse::wikidot_crossed_alignment_context(parser, list_end, list_end)
        && !(never_close_unclosed && items.len() > 1)
        && !(nested && {
            let after_list = parser.full_text().inner().get(list_end..).unwrap_or("");
            wikidot_after_list_is_adjacent_split_lead_explicit_list(after_list)
                || wikidot_after_list_is_adjacent_blank_li_explicit_list(after_list)
        })
    {
        let after_list = parser.full_text().inner().get(list_end..).unwrap_or("");
        let root_pipe_tail_keep_para = !nested
            && parser.body_end_boundaries_is_empty()
            && (scored_trailing_blank_prose
                || wikidot_after_scored_close_is_divalign_or_blank_list(after_list));
        let item_count = items.len();
        for &idx in partial_item_indices {
            if scored_trailing_blank_prose && idx + 1 < item_count {
                continue;
            }
            if let Some(ListItem::Elements { elements, .. }) = items.get_mut(idx) {
                if root_pipe_tail_keep_para
                    && wikidot_li_has_simple_table_before_last_para(elements)
                {
                    continue;
                }
                if wikidot_li_after_table_line_para(elements)
                    || (nested
                        && elements.split_last().is_some_and(|(_, head)| {
                            head.iter().any(|element| {
                                matches!(
                                    element,
                                    Element::Container(container)
                                        if container.ctype() == ContainerType::Paragraph
                                )
                            })
                        }))
                {
                    continue;
                }
                unwrap_wikidot_scored_li_paragraphs(elements);
            }
        }
    }
}

#[cfg(test)]
mod scored_deflist_tests {
    use super::*;
    use crate::tree::DefinitionListItem;

    fn dl_item(key: &'static str, val: &'static str) -> DefinitionListItem<'static> {
        DefinitionListItem {
            key_string: Cow::Borrowed(key),
            key_elements: vec![text!(key)],
            value_elements: vec![text!(val)],
        }
    }

    #[test]
    fn collect_top_li_bodies_tracks_nesting_and_malformed_tags() {
        assert!(wikidot_collect_top_li_bodies("[[ul_").is_empty());
        assert_eq!(
            wikidot_collect_top_li_bodies(
                "[[ul_]]\n[[li]]a\n[[ul]]\n[[li]]i[[/li]]\n[[/ul]]\n: x : y[[/li]]\n[[li]]b[[/li]]\n[[/ul]]\n"
            ),
            vec!["a\n[[ul]]\n[[li]]i[[/li]]\n[[/ul]]\n: x : y", "b"]
        );
        assert!(wikidot_collect_top_li_bodies("[[ul_]]\n[[li x").is_empty());
        assert_eq!(
            wikidot_collect_top_li_bodies("[[ul_]]\n[[x]][[li]]ok[[/li]]\n[[/ul]]"),
            vec!["ok"]
        );
        assert_eq!(
            wikidot_collect_top_li_bodies("[[ul_]]\n[[li]]a[[li]]b[[/li]]\n[[/ul]]"),
            vec!["a[[li]]b"]
        );
        assert!(wikidot_collect_top_li_bodies("[[ul_]]\n[[/li]]\n[[/ul]]").is_empty());
    }

    #[test]
    fn li_body_ends_on_defline_shapes() {
        assert!(wikidot_li_body_ends_on_defline("next\n: a : b"));
        assert!(wikidot_li_body_ends_on_defline("next\n: a : b  \r"));
        assert!(!wikidot_li_body_ends_on_defline("next\n: a : b\n"));
        assert!(!wikidot_li_body_ends_on_defline("next\nplain"));
    }

    #[test]
    fn scored_wrap_skips_empty_paragraph_line() {
        let mut elements = vec![
            text!("[[li_]]"),
            Element::LineBreak,
            text!("[[li_]]"),
            Element::LineBreak,
            Element::LineBreak,
            text!("[[/li]]"),
        ];
        wrap_wikidot_malformed_scored_items(&mut elements, false);
        assert_eq!(elements.len(), 3);
        assert!(matches!(elements[0], Element::Text(_)));
        assert!(matches!(elements[1], Element::Container(_)));
        assert!(matches!(&elements[2], Element::Text(t) if &**t == "[[/li]]"));
    }

    #[test]
    fn reconcile_nested_scored_strips_literal_li_close() {
        let mut elements = vec![Element::List {
            ltype: ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![text!("a[[/li]]b")]),
                attributes: AttributeMap::new(),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }];
        reconcile_wikidot_nested_scored_literal_li_close(&mut elements, false, "", false);
        assert!(matches!(
            &elements[0],
            Element::List { items, .. }
                if matches!(&items[0], ListItem::Elements { elements, .. }
                    if matches!(&elements[..], [Element::Text(t)] if &**t == "ab"))
        ));
    }

    #[test]
    fn scored_blank_runs_split_and_drop_breaks() {
        let source = "x\n\ny";
        let b_tail = Element::Text(std::borrow::Cow::Borrowed(&source[3..4]));
        let mut pending = vec![Element::LineBreak, b_tail.clone()];
        wikidot_wrap_scored_blank_runs(source, &mut pending);
        assert_eq!(pending, vec![b_tail]);

        let source = "a\n\nb";
        let a = Element::Text(std::borrow::Cow::Borrowed(&source[0..1]));
        let b = Element::Text(std::borrow::Cow::Borrowed(&source[3..4]));
        let mut pending = vec![a.clone(), Element::LineBreak, b.clone()];
        wikidot_wrap_scored_blank_runs(source, &mut pending);
        assert_eq!(pending.len(), 2);
        assert_eq!(pending[0], a);
        assert!(matches!(
            &pending[1],
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
                    && matches!(container.elements(), [el] if *el == b)
        ));
    }

    #[test]
    fn scored_close_space_blank_content_requires_following_content() {
        assert!(!wikidot_after_scored_close_has_space_blank_content(" \n "));
        assert!(wikidot_after_scored_close_has_space_blank_content(
            " \n\ntext"
        ));
    }

    #[test]
    fn scored_trailing_unwrap_processes_partial_item_paragraph() {
        use crate::parsing::parser::Parser;
        let page_info = crate::data::PageInfo::dummy();
        let settings = crate::settings::WikitextSettings::from_mode(
            crate::settings::WikitextMode::Page,
            crate::layout::Layout::Wikidot,
        );
        let source = "[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let mut items = vec![ListItem::Elements {
            elements: Box::new(vec![
                text!("x"),
                Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    vec![text!("tail")],
                    AttributeMap::new(),
                ))),
            ]),
            attributes: AttributeMap::new(),
        }];
        apply_wikidot_scored_trailing_unwrap(
            &parser,
            source.len(),
            true,
            true,
            false,
            false,
            false,
            false,
            false,
            &mut items,
            &[0],
            &[],
        );
        assert!(matches!(
            &items[0],
            ListItem::Elements { elements, .. }
                if matches!(elements.as_slice(), [Element::Text(_), Element::Text(_)])
        ));
    }

    #[test]
    fn neutralize_unterminated_explicit_item_shapes() {
        let mut items = vec![
            ListItem::Elements {
                elements: Box::new(vec![
                    text!("next"),
                    Element::LineBreak,
                    Element::DefinitionList(vec![dl_item("a", "b")]),
                ]),
                attributes: AttributeMap::new(),
            },
            ListItem::Elements {
                elements: Box::new(vec![text!("tail")]),
                attributes: AttributeMap::new(),
            },
        ];
        neutralize_wikidot_scored_block_boundary_deflist(
            &mut items,
            "[[ul_]]\n[[li]]next\n: a : b[[/li]]\n[[li]]tail[[/li]]\n[[/ul]]",
            "\n",
        );
        assert!(matches!(
            &items[0],
            ListItem::Elements { elements, .. }
                if !elements.iter().any(|el| matches!(el, Element::DefinitionList(_)))
        ));

        let mut crossed = vec![
            ListItem::Elements {
                elements: Box::new(vec![
                    text!("a"),
                    Element::LineBreak,
                    Element::DefinitionList(vec![dl_item("x", "y")]),
                ]),
                attributes: AttributeMap::new(),
            },
            ListItem::Elements {
                elements: Box::new(vec![text!("b")]),
                attributes: AttributeMap::new(),
            },
        ];
        neutralize_wikidot_scored_block_boundary_deflist(
            &mut crossed,
            "[[ul_]]\n[[li]]a\n: x : y[[/li]]\n[[li]]b\n[[/li]]\n[[/ul]]",
            "\n",
        );
        assert!(matches!(
            &crossed[0],
            ListItem::Elements { elements, .. }
                if elements.iter().any(|el| matches!(el, Element::DefinitionList(_)))
        ));
    }

    #[test]
    fn scored_blank_runs_accept_empty_pending() {
        let mut pending = Vec::new();
        wikidot_wrap_scored_blank_runs("", &mut pending);
        assert!(pending.is_empty());
    }

    #[test]
    fn scored_trailing_unwrap_skips_non_element_items() {
        use crate::parsing::parser::Parser;
        let page_info = crate::data::PageInfo::dummy();
        let settings = crate::settings::WikitextSettings::from_mode(
            crate::settings::WikitextMode::Page,
            crate::layout::Layout::Wikidot,
        );
        let source = "[[ul_]]\n[[li]]x[[/li]]\n[[/ul]]";
        let tokenization = crate::tokenize(source);
        let parser = Parser::new(&tokenization, &page_info, &settings);
        let mut items = vec![ListItem::SubList {
            element: Box::new(Element::LineBreak),
        }];
        apply_wikidot_scored_trailing_unwrap(
            &parser,
            source.len(),
            true,
            true,
            false,
            false,
            false,
            false,
            false,
            &mut items,
            &[0],
            &[],
        );
        assert!(matches!(items[0], ListItem::SubList { .. }));
    }

    #[test]
    fn scored_blank_line_helpers_return_false_for_trimmed_empty_lines() {
        assert!(!wikidot_after_scored_close_has_blank_line_prose("x"));
        assert!(!wikidot_after_scored_close_has_footnote_blank_content("x"));
        assert!(!wikidot_after_scored_close_has_blank_line_prose("\n"));
        assert!(!wikidot_after_scored_close_has_footnote_blank_content("\n"));
        assert!(!wikidot_after_scored_close_has_blank_line_prose("\n\n\r"));
        assert!(!wikidot_after_scored_close_has_footnote_blank_content(
            "\n\n\r"
        ));
    }
}
