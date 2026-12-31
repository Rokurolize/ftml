/*
 * parsing/rule/impls/block/blocks/list/last_run.rs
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

//! Whether Wikidot wraps the last run of an explicit list item in a paragraph.
//!
//! Wikidot's paragraph rule wraps a run that a blank line ends, unless a block
//! starts before that blank line. Explicit list tags are not blocks, so the run
//! reaches past them, into later items and beyond the list.

use super::Parser;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Position {
    AfterClose,
    ItemStart,
    ItemText,
    AfterNestedList,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Follower {
    Text,
    Div,
    Code,
    Table,
    PipeTable,
    Html,
    Math,
    Tabview,
    Bibliography,
    Toc,
    Align,
    AlignedImage,
    Image,
    LineBlock,
    Clear,
    NativeList,
    DefinitionList,
    CenterLine,
}

/// Returns `None` for text between two items, which Wikidot moves elsewhere,
/// and for lists that do not close.
///
/// `remainder` starts after the item's body. Lines after the first carry
/// `quote_depth` quote marks, and the run ends with the quote.
pub(super) fn wikidot_last_run_is_paragraph(
    remainder: &str,
    quote_depth: usize,
) -> Option<bool> {
    run_is_paragraph(remainder, quote_depth, 1, |_| None)
}

/// `verdict_at` can overrule the general rule for what follows the lists at an
/// offset in `remainder`.
fn run_is_paragraph(
    remainder: &str,
    quote_depth: usize,
    mut depth: usize,
    verdict_at: impl Fn(usize) -> Option<Option<bool>>,
) -> Option<bool> {
    let in_list = depth > 0;
    let mut position = Position::AfterClose;
    let mut newlines = 0usize;
    let mut spaced_close = false;
    let mut blank_end = false;
    let mut next_line_start = 0usize;
    for (index, line) in remainder.split('\n').enumerate() {
        crate::work::record_work(1);
        let line_start = next_line_start;
        next_line_start += line.len() + 1;
        let mut rest = line;
        if index > 0 {
            newlines += 1;
            let Some(body) = strip_quote_marks(line, quote_depth) else {
                break;
            };
            rest = body;
            // Live drops a `>` row without a space, so it ends no paragraph.
            if body.is_empty() && quote_depth > 0 && !in_list {
                newlines -= 1;
                continue;
            }
        }
        loop {
            let spaced = rest.starts_with([' ', '\t']);
            rest = rest.trim_start_matches([' ', '\t', '\r']);
            if rest.is_empty() {
                blank_end |= !in_list && quote_depth > 0 && (newlines > 0 || spaced);
                spaced_close |= spaced && newlines == 0 && depth == 0;
                break;
            }
            blank_end = false;
            let blank = newlines > 1;
            if spaced_close && blank {
                return Some(true);
            }
            let blank = blank || spaced_close;
            if let Some(tag) = list_tag(rest)
                .filter(|tag| in_list || depth > 0 || !tag.item && !tag.close)
            {
                if position == Position::ItemText && blank {
                    return Some(true);
                }
                match (tag.item, tag.close) {
                    (true, false) => position = Position::ItemStart,
                    (true, true) => position = Position::AfterClose,
                    (false, false) => {
                        depth += 1;
                        position = Position::AfterClose;
                    }
                    (false, true) => {
                        depth = depth.saturating_sub(1);
                        position = if depth > 0 {
                            Position::AfterNestedList
                        } else {
                            Position::AfterClose
                        };
                    }
                }
                newlines = 0;
                spaced_close = false;
                rest = &rest[tag.len..];
                continue;
            }
            let follower = follower(rest);
            match position {
                Position::AfterClose if depth > 0 => return None,
                Position::AfterClose => {
                    if quote_depth > 0 && !in_list && rest.starts_with('>') {
                        return Some(true);
                    }
                    let offset = line_start + line.len() - rest.len();
                    return verdict_at(offset).unwrap_or_else(|| {
                        Some(!stays_bare_after_list(follower, blank))
                    });
                }
                Position::ItemText if blank => return Some(true),
                Position::AfterNestedList
                    if !matches!(
                        follower,
                        Follower::Text | Follower::PipeTable | Follower::DefinitionList
                    ) || blank && follower != Follower::Text =>
                {
                    return Some(!stays_bare_after_list(follower, blank));
                }
                _ => {
                    if let Some(verdict) = item_verdict(follower, position, newlines == 0)
                    {
                        return Some(verdict);
                    }
                }
            }
            position = Position::ItemText;
            newlines = 0;
            let Some(next) = rest
                .match_indices("[[")
                .find(|(at, _)| list_tag(&rest[*at..]).is_some())
            else {
                break;
            };
            rest = &rest[next.0..];
        }
    }
    (depth == 0).then_some(blank_end)
}

/// Whether Wikidot wraps the run before the list at `list_start` in a
/// paragraph. Returns `None` when the text after the list does not settle it.
pub(crate) fn wikidot_run_before_list_is_paragraph(
    parser: &Parser<'_, '_>,
    list_start: usize,
    quote_depth: usize,
) -> Option<bool> {
    let source = parser.full_text().inner();
    run_is_paragraph(&source[list_start..], quote_depth, 0, |offset| {
        let byte = list_start + offset;
        if let Some(pair) = parser.wikidot_block_pair_at_closer_byte(byte) {
            return pair.scored.then_some(Some(false));
        }
        let next = &source[byte..];
        if next.starts_with("[[a_") || next.starts_with("[[span_") {
            let heads_block = next
                .split_once('\n')
                .is_some_and(|(_, body)| follower(body) == Follower::LineBlock);
            return Some(heads_block.then_some(false));
        }
        let block_inside_line = next
            .split('\n')
            .next()
            .unwrap_or(next)
            .match_indices("[[")
            .any(|(at, _)| at > 0 && follower(&next[at..]) == Follower::Div);
        let unpaired_block = follower(next) == Follower::Div
            && parser.wikidot_block_pair_at_head_byte(byte).is_none();
        (block_inside_line || unpaired_block).then_some(None)
    })
}

fn stays_bare_after_list(follower: Follower, blank: bool) -> bool {
    use Follower::*;
    if blank {
        matches!(follower, PipeTable | Image | DefinitionList)
    } else {
        matches!(follower, Div | LineBlock | Bibliography | Image)
    }
}

/// `None` when the run continues past `follower`.
fn item_verdict(follower: Follower, position: Position, same_line: bool) -> Option<bool> {
    use Follower::*;
    match follower {
        Text => None,
        Table | AlignedImage => Some(true),
        Image => Some(false),
        Div if position == Position::ItemStart => Some(false),
        _ if same_line => None,
        PipeTable | DefinitionList if position != Position::ItemText => None,
        PipeTable | DefinitionList | Tabview => Some(false),
        Align => Some(true),
        Html | CenterLine if position == Position::ItemStart => None,
        _ => Some(position == Position::ItemText),
    }
}

fn strip_quote_marks(mut line: &str, quote_depth: usize) -> Option<&str> {
    for _ in 0..quote_depth {
        line = line.trim_start_matches([' ', '\t']).strip_prefix('>')?;
    }
    Some(line)
}

struct ListTag {
    item: bool,
    close: bool,
    len: usize,
}

fn list_tag(source: &str) -> Option<ListTag> {
    let inner = source.strip_prefix("[[")?;
    let name = inner.strip_prefix('/').unwrap_or(inner);
    let item = match name.get(..2)? {
        tag if tag.eq_ignore_ascii_case("li") => true,
        tag if tag.eq_ignore_ascii_case("ul") || tag.eq_ignore_ascii_case("ol") => false,
        _ => return None,
    };
    let scored = name[2..].strip_prefix('_').unwrap_or(&name[2..]);
    if !scored.starts_with([']', ' ', '\t']) {
        return None;
    }
    Some(ListTag {
        item,
        close: name.len() < inner.len(),
        len: source.find("]]")? + 2,
    })
}

fn follower(line: &str) -> Follower {
    use Follower::*;
    if let Some(tag) = line.strip_prefix("[[") {
        let end = tag.find([']', ' ', '\t']).unwrap_or(tag.len());
        let ends_line = tag.split_once("]]").is_none_or(|(_, tail)| {
            tail.lines()
                .next()
                .is_none_or(|tail| tail.trim().is_empty())
        });
        return match tag[..end].to_ascii_lowercase().as_str() {
            "div" | "div_" | "note" | "collapsible" if !ends_line => Text,
            "div" | "div_" | "note" | "collapsible" => Div,
            "code" => Code,
            "table" => Table,
            "html" | "iframe" => Html,
            "math" => Math,
            "tabview" | "tabs" => Tabview,
            "bibliography" => Bibliography,
            "toc" => Toc,
            "=" | "==" | "<" | ">" => Align,
            "image" => Image,
            "=image" | "<image" | ">image" | "f<image" | "f>image" => AlignedImage,
            _ => Text,
        };
    }
    let pluses = line.bytes().take_while(|byte| *byte == b'+').count();
    if (1..=6).contains(&pluses) && line[pluses..].starts_with(' ')
        || line.starts_with("----")
        || line.starts_with('>')
    {
        LineBlock
    } else if line.starts_with("~~~~") {
        Clear
    } else if line.starts_with("||") {
        PipeTable
    } else if line.starts_with("* ") || line.starts_with("# ") {
        NativeList
    } else if line.starts_with(": ") {
        DefinitionList
    } else if line.starts_with("= ") {
        CenterLine
    } else {
        Text
    }
}

#[cfg(test)]
mod tests {
    use super::wikidot_last_run_is_paragraph;

    #[test]
    fn last_run_verdict_follows_the_next_blank_line_or_block() {
        for (remainder, expected) in [
            ("[[/li]]\n[[/ul]]", false),
            ("[[/li]]\r\n[[/ul]]\r\ntext", true),
            ("[[/li]]\n[[li]]y[[/li]]\n[[/ul]]\ntext", true),
            ("[[/li]]\n[[li]]y[[/li]]\n[[/UL]]\n+ h", false),
            ("[[/li]]\n[[/ul]]\n\n+ h", true),
            ("[[/li]]\n[[/ul]]\n= c", true),
            ("[[/li]]\n[[/ul]]\n\n||a||", false),
            ("[[/li]]\n[[/ul]]\n[[ul]]\n[[li]]y[[/li]]\n[[/ul]]", false),
            ("[[/li]]\n[[li]]y\n\nw[[/li]]\n[[/ul]]", true),
            ("[[/li]]\n[[li]]y\n\n[[/li]]\n[[/ul]]", true),
            ("[[/li]]\n[[li]]\n\ny[[/li]]\n[[/ul]]", false),
            (
                "[[/li]]\n[[li]]\n[[div]]\nd\n[[/div]]\n[[/li]]\n[[/ul]]\ntext",
                false,
            ),
            (
                "[[/li]]\n[[li]]y\n[[div]]\nd\n[[/div]]\n[[/li]]\n[[/ul]]",
                true,
            ),
            (
                "[[/li]]\n[[li]]\n[[code]]\nc\n[[/code]]\n[[/li]]\n[[/ul]]\ntext",
                false,
            ),
            (
                "[[/li]]\n[[li]][[code]]\nc\n[[/code]]\n[[/li]]\n[[/ul]]",
                false,
            ),
            (
                "[[/li]]\n[[li]]\n[[math]]\nx\n[[/math]]\n[[/li]]\n[[/ul]]\ntext",
                false,
            ),
            (
                "[[/li]]\n[[li]]y\n[[tabview]]\n[[/li]]\n[[/ul]]\ntext",
                false,
            ),
            ("[[/li]]\n[[li]]\n[[table]]\n[[/li]]\n[[/ul]]", true),
            ("[[/li]]\n[[li]]y\n[[toc]]\n[[/li]]\n[[/ul]]", true),
            (
                "[[/li]]\n[[li]]\n[[bibliography]]\n: a : b\n[[/bibliography]]\n[[/li]]\n[[/ul]]\ntext",
                false,
            ),
            ("[[/li]]\n[[li]]\n[[=]]\nc\n[[/=]]\n[[/li]]\n[[/ul]]", true),
            ("[[/li]]\n[[li]]\n[[=image a]]\n[[/li]]\n[[/ul]]", true),
            (
                "[[/li]]\n[[li]]\n[[image a]]\n[[/li]]\n[[/ul]]\ntext",
                false,
            ),
            ("[[/li]]\n[[li]]\n* n\n[[/li]]\n[[/ul]]\ntext", false),
            ("[[/li]]\n[[li]]\n||a||\n[[/li]]\n[[/ul]]\ntext", true),
            ("[[/li]]\n[[li]]y\n: a : b\n[[/li]]\n[[/ul]]\ntext", false),
            (
                "[[/li]]\n[[li]]\n[[html]]\nh\n[[/html]]\n[[/li]]\n[[/ul]]\ntext",
                true,
            ),
            (
                "[[/li]]\n[[li]]y\n[[ol]]\n[[li]]w[[/li]]\n[[/ol]]\nv[[/li]]\n[[/ul]]\ntext",
                true,
            ),
            (
                "[[/li]]\n[[li]]\n[[ul]]\n[[/ul]]\n+ h\n[[/li]]\n[[/ul]]\ntext",
                false,
            ),
            (
                "[[/li]]\n[[li]]\n[[ul]]\n[[/ul]]\n\n+ h\n[[/li]]\n[[/ul]]",
                true,
            ),
            (
                "[[/li]]\n[[li]]\n[[ul]]\n[[/ul]]\n||a||\n[[/li]]\n[[/ul]]\ntext",
                true,
            ),
            (
                "[[/li]]\n[[/ul]]\n[[ul]]\n[[li]]\ny\n[[ul]]\n[[li]]w[[/li]]\n[[/ul]]\nv\n[[/li]]\n[[/ul]]\nnext",
                true,
            ),
            (
                "[[/li]]\n[[/ul]]\n\n[[ol_]]\n[[li]]z[[/li]]\n[[/ol]]",
                false,
            ),
            ("[[/li]]\n[[/ul]]\n[[list]]", true),
            ("[[/li]]\n[[/ul]]\n~~~~", true),
            ("[[/li]]\n[[li]][[div]]d[[/div]][[/li]]\n[[/ul]]", false),
            (
                "[[/li]]\n[[li]][[div]]d[[/div]][[/li]]\n[[/ul]]\ntext",
                true,
            ),
            ("[[/li]]\n[[/ul]] \n+ h", true),
            ("[[/li]]\n[[/ul]] \n||a||", false),
            ("[[/li]]\n[[/ul]] \n\n||a||", true),
            ("[[/li]]\n[[/ul]] \n[[ul]]\n[[li]]y[[/li]]\n[[/ul]]", false),
        ] {
            assert_eq!(
                wikidot_last_run_is_paragraph(remainder, 0),
                Some(expected),
                "{remainder:?}"
            );
        }
        for (remainder, quote_depth, expected) in [
            ("[[/li]]\n> [[/ul]]\n> text", 1, Some(true)),
            ("[[/li]]\n> [[/ul]]\ntext", 1, Some(false)),
            ("[[/li]]\nloose\n[[/ul]]", 0, None),
            ("[[/li]]\n[[/ul]]\n\n[[ul]]\n[[li]]z", 0, None),
        ] {
            assert_eq!(
                wikidot_last_run_is_paragraph(remainder, quote_depth),
                expected,
                "{remainder:?}"
            );
        }
    }
}
