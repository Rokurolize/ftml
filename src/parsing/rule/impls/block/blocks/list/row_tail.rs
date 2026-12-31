/*
 * parsing/rule/impls/block/blocks/list/row_tail.rs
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

use crate::tree::{Element, TableType};

#[derive(Debug, Clone, Copy)]
pub(crate) struct WikidotListRowTail {
    pub(crate) item_start: usize,
    pub(crate) row_end: usize,
    pub(crate) discard_until: usize,
    pub(crate) paragraph_start: usize,
    pub(crate) list_and_table_tokens: usize,
}

impl WikidotListRowTail {
    pub(crate) fn after_list_head(source: &str, head: usize) -> Option<Self> {
        let row = head + source.get(head..)?.find('\n')? + 1;
        Self::at_row(source, row).filter(|_| head == 0 || source[..head].ends_with('\n'))
    }

    pub(crate) fn at_row(source: &str, row: usize) -> Option<Self> {
        let before = source.get(..row)?.strip_suffix('\n')?;
        let head = before.rfind('\n').map_or(0, |newline| newline + 1);
        let header = before[head..].trim_end_matches('\r');
        let (closer, items) = if let Some(items) = header.strip_prefix("[[ul]]") {
            ("[[/ul]]", items)
        } else {
            ("[[/ol]]", header.strip_prefix("[[ol]]")?)
        };
        let mut item_start = head + "[[ul]]".len();
        let mut item_count = 1;
        let mut item = items.strip_prefix("[[li]]")?;
        while let Some((body, rest)) = item.split_once("[[/li]][[li]]") {
            if !plain_line(body) {
                return None;
            }
            item_start += body.len() + "[[/li]][[li]]".len();
            item = rest;
            item_count += 1;
        }
        if !plain_line(item) {
            return None;
        }

        let (line, after_row) = source[row..].split_once('\n')?;
        let row_end = row + line.trim_end_matches('\r').len();
        let cells = line
            .trim_end_matches('\r')
            .strip_suffix(closer)?
            .strip_suffix("[[/li]]")?
            .trim_end_matches([' ', '\t'])
            .strip_prefix("||")?
            .strip_suffix("||")?;
        let cells = cells.split("||").filter(|cell| !cell.is_empty()).count();
        if cells == 0 {
            return None;
        }

        let (follower, next) = after_row.split_once('\n')?;
        let follower = follower.trim();
        let mut discard_until = row_end;
        let mut native_list_tokens = 0;
        let after_blank = if follower.is_empty() {
            next
        } else {
            let (blank, after_blank) = next.split_once('\n')?;
            if !blank.trim().is_empty() {
                return None;
            }
            if follower
                .strip_prefix("* ")
                .or_else(|| follower.strip_prefix("# "))
                .is_some_and(plain_line)
            {
                native_list_tokens = 4;
            } else if plain_line(follower) {
                discard_until = source.len() - next.len() - 1;
                if source.as_bytes()[discard_until - 1] == b'\r' {
                    discard_until -= 1;
                }
            } else {
                return None;
            }
            after_blank
        };
        let paragraph = after_blank.trim();
        if paragraph.is_empty() || paragraph.contains('\n') {
            return None;
        }

        Some(Self {
            item_start,
            row_end,
            discard_until,
            paragraph_start: source.len() - after_blank.len(),
            list_and_table_tokens: 2
                + 2 * item_count
                + 4
                + 2 * cells
                + native_list_tokens,
        })
    }
    pub(crate) fn split_follower_paragraph<'t>(
        segments: &mut [Vec<Element<'t>>],
    ) -> Option<(Vec<Element<'t>>, Vec<Element<'t>>)> {
        if segments.len() == 2 && segments[1].iter().all(Element::paragraph_safe) {
            let paragraph = std::mem::take(&mut segments[1]);
            let body = std::mem::take(&mut segments[0]);
            Some((body, paragraph))
        } else if segments.len() == 1 {
            let body = &mut segments[0];
            let split = body
                .iter()
                .rposition(|element| {
                    matches!(element, Element::Table(table) if table.table_type == TableType::Simple)
                })
                .filter(|&index| {
                    index + 1 < body.len()
                        && body[index + 1..]
                            .iter()
                            .all(Element::paragraph_safe)
                });
            split.map(|index| {
                let paragraph = body.split_off(index + 1);
                let body = std::mem::take(body);
                (body, paragraph)
            })
        } else {
            None
        }
    }
}

fn plain_line(line: &str) -> bool {
    !line.trim().is_empty()
        && line
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, ' ' | '\t'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{AttributeMap, Table};

    const DT13: &str = "[[ul]][[li]]0[[/li]][[li]]text\n|| h ||[[/li]][[/ul]]\n\n[reader@example.org [[$tli$]]]";
    const DT14: &str = "[[ul]][[li]]0[[/li]][[li]]text\n|| h ||[[/li]][[/ul]]\nthen\n\n[reader@example.org [[$tli$]]]";
    const DT15: &str = "[[ul]][[li]]0[[/li]][[li]]text\n|| h ||[[/li]][[/ul]]\n* y\n\n[reader@example.org [[$tli$]]]";

    fn simple_table() -> Element<'static> {
        Element::Table(Box::new(Table {
            table_type: TableType::Simple,
            attributes: AttributeMap::new(),
            rows: Vec::new(),
        }))
    }

    fn advanced_table() -> Element<'static> {
        Element::Table(Box::new(Table {
            table_type: TableType::Advanced,
            attributes: AttributeMap::new(),
            rows: Vec::new(),
        }))
    }

    #[test]
    fn at_row_accepts_the_captured_shapes() {
        let row = DT13.find("||").unwrap();
        let tail = WikidotListRowTail::at_row(DT13, row).unwrap();
        assert_eq!(tail.item_start, DT13.find("[[li]]text").unwrap());
        assert_eq!(tail.row_end, row + "|| h ||[[/li]][[/ul]]".len());
        assert_eq!(tail.discard_until, tail.row_end);
        assert_eq!(
            tail.paragraph_start,
            DT13.find("[reader@example.org").unwrap()
        );
        assert_eq!(tail.list_and_table_tokens, 12);

        let tail = WikidotListRowTail::at_row(DT14, DT14.find("||").unwrap()).unwrap();
        assert_eq!(tail.discard_until, DT14.find("then").unwrap() + 4);
        assert_eq!(tail.list_and_table_tokens, 12);

        let tail = WikidotListRowTail::at_row(DT15, DT15.find("||").unwrap()).unwrap();
        assert_eq!(tail.discard_until, tail.row_end);
        assert_eq!(tail.list_and_table_tokens, 16);

        let tail = WikidotListRowTail::after_list_head(DT13, 0).unwrap();
        assert_eq!(tail.row_end, row + "|| h ||[[/li]][[/ul]]".len());
        assert!(WikidotListRowTail::after_list_head(DT13, 1).is_none());
    }

    #[test]
    fn at_row_rejects_neighbouring_shapes() {
        let non_plain_item = "[[ul]][[li]]0![[/li]][[li]]text\n|| h ||[[/li]][[/ul]]\n\n[reader@example.org [[$tli$]]]";
        let row = non_plain_item.find("||").unwrap();
        assert!(WikidotListRowTail::at_row(non_plain_item, row).is_none());

        let empty_cells = "[[ul]][[li]]0[[/li]][[li]]text\n||||[[/li]][[/ul]]\n\n[reader@example.org [[$tli$]]]";
        let row = empty_cells.find("||").unwrap();
        assert!(WikidotListRowTail::at_row(empty_cells, row).is_none());

        let no_blank = "[[ul]][[li]]0[[/li]][[li]]text\n|| h ||[[/li]][[/ul]]\nthen\n[reader@example.org [[$tli$]]]\n";
        let row = no_blank.find("||").unwrap();
        assert!(WikidotListRowTail::at_row(no_blank, row).is_none());

        let markup_follower = "[[ul]][[li]]0[[/li]][[li]]text\n|| h ||[[/li]][[/ul]]\n[[span]]x\n\n[reader@example.org [[$tli$]]]";

        let no_paragraph = "[[ul]][[li]]0[[/li]][[li]]text\n|| h ||[[/li]][[/ul]]\n\n";
        let row = no_paragraph.find("||").unwrap();
        assert!(WikidotListRowTail::at_row(no_paragraph, row).is_none());
        let row = markup_follower.find("||").unwrap();
        assert!(WikidotListRowTail::at_row(markup_follower, row).is_none());
    }

    #[test]
    fn at_row_handles_crlf_follower() {
        let crlf = "[[ul]][[li]]0[[/li]][[li]]text\r\n|| h ||[[/li]][[/ul]]\r\nthen\r\n\r\n[reader@example.org [[$tli$]]]";
        let row = crlf.find("||").unwrap();
        let tail = WikidotListRowTail::at_row(crlf, row).unwrap();
        assert_eq!(tail.discard_until, crlf.find("then\r\n").unwrap() + 4);
        assert_eq!(
            tail.paragraph_start,
            crlf.find("[reader@example.org").unwrap()
        );
    }

    #[test]
    fn split_follower_paragraph_shapes() {
        let mut segments = vec![vec![Element::LineBreak], vec![Element::LineBreak]];
        let (body, paragraph) =
            WikidotListRowTail::split_follower_paragraph(&mut segments).unwrap();
        assert_eq!(body.len(), 1);
        assert_eq!(paragraph.len(), 1);

        let mut segments = vec![vec![Element::LineBreak], vec![simple_table()]];
        assert!(WikidotListRowTail::split_follower_paragraph(&mut segments).is_none());

        let mut segments =
            vec![vec![Element::LineBreak, simple_table(), Element::LineBreak]];
        let (body, paragraph) =
            WikidotListRowTail::split_follower_paragraph(&mut segments).unwrap();
        assert_eq!(body.len(), 2);
        assert_eq!(paragraph.len(), 1);

        let mut segments = vec![vec![simple_table()]];
        assert!(WikidotListRowTail::split_follower_paragraph(&mut segments).is_none());

        let mut segments = vec![vec![simple_table(), advanced_table()]];
        assert!(WikidotListRowTail::split_follower_paragraph(&mut segments).is_none());

        let mut segments: Vec<Vec<Element>> = vec![vec![], vec![], vec![]];
        assert!(WikidotListRowTail::split_follower_paragraph(&mut segments).is_none());

        let mut segments: Vec<Vec<Element>> = Vec::new();
        assert!(WikidotListRowTail::split_follower_paragraph(&mut segments).is_none());
    }
}
