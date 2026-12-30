/*
 * parsing/wikidot_scored.rs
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

#![allow(dead_code)]

/// Wikidot construct kinds that support scored (`[[tag_ ...]]`) / unscored (`[[tag ...]]`) forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ScoredConstruct {
    Anchor,
    Div,
    Table,
    List,
    Span,
    Size,
}

/// Whether `pos` is the second bracket of a complete `[[[...]]]`
/// triple link, which the reference tokenizes as a link first, so
/// the `[[<tag>` at `pos` is never a scored opener. An incomplete
/// `[[[` (no `]]]` before the next `[[`) leaves the inner opener
/// live, matching the reference's spare-bracket anchor pairing.
pub(crate) fn inside_triple_link(source: &str, pos: usize) -> bool {
    if pos == 0 || source.as_bytes()[pos - 1] != b'[' {
        return false;
    }
    let Some(rest) = source.get(pos + 2..) else {
        return false;
    };
    let Some(close) = rest.find("]]]") else {
        return false;
    };
    !rest[..close].contains("[[")
}

impl ScoredConstruct {
    /// Canonical lowercase Wikidot tag name for this construct.
    pub(crate) const fn tag_name(self) -> &'static str {
        match self {
            Self::Anchor => "a",
            Self::Div => "div",
            Self::Table => "table",
            Self::List => "ul",
            Self::Span => "span",
            Self::Size => "size",
        }
    }

    /// Match a `[[<tag>` or `[[<tag>_` opener at `pos` in `source`.
    ///
    /// Returns `(is_scored, opener_end)` where `opener_end` is the byte offset immediately
    /// after the closing `]]` on the same line (or across attributes without nested `[[`).
    pub(crate) fn match_opener_at(
        self,
        source: &str,
        pos: usize,
    ) -> Option<(bool, usize)> {
        if inside_triple_link(source, pos) {
            return None;
        }
        let rest = source.get(pos..)?;
        if !rest.starts_with("[[") {
            return None;
        }
        let tag = self.tag_name();
        let after_brackets = &rest[2..];
        let head = after_brackets.get(..tag.len())?;
        if !head.eq_ignore_ascii_case(tag) {
            return None;
        }
        let after_tag = &after_brackets[tag.len()..];
        let (scored, attr_start) =
            if let Some(after_underscore) = after_tag.strip_prefix('_') {
                (true, after_underscore)
            } else {
                (false, after_tag)
            };
        if !(attr_start.starts_with("]]")
            || attr_start
                .as_bytes()
                .first()
                .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n')))
        {
            return None;
        }
        let close_rel = attr_start.find("]]")?;
        if attr_start[..close_rel].contains("[[") {
            return None;
        }
        let consumed = 2 + tag.len() + usize::from(scored) + close_rel + 2;
        Some((scored, pos + consumed))
    }

    fn last_closer(self, source: &str) -> Option<usize> {
        source
            .rmatch_indices("[[/")
            .map(|(pos, _)| pos)
            .find(|&pos| self.match_closer_at(source, pos).is_some())
    }

    pub(crate) fn nested_closer(self, source: &str, body_start: usize) -> Option<usize> {
        let mut depth = 0usize;
        let mut pos = body_start;
        while let Some(offset) = source.get(pos..)?.find("[[") {
            pos += offset;
            if let Some((_, end)) = self.match_opener_at(source, pos) {
                depth += 1;
                pos = end;
            } else if self.match_closer_at(source, pos).is_none() {
                pos += 2;
            } else if depth == 0 {
                return Some(pos);
            } else {
                depth -= 1;
                pos += 2;
            }
        }
        None
    }

    /// Match `[[/<tag>]]` at `pos` in `source`, returning the byte offset after `]]`.
    pub(crate) fn match_closer_at(self, source: &str, pos: usize) -> Option<usize> {
        let rest = source.get(pos..)?;
        let tag = self.tag_name();
        let total = 3 + tag.len() + 2;
        let slice = rest.get(..total)?;
        if slice
            .strip_prefix("[[/")
            .and_then(|s| s.strip_suffix("]]"))
            .is_some_and(|inner| inner.eq_ignore_ascii_case(tag))
        {
            Some(pos + total)
        } else {
            None
        }
    }
}

struct OpenTag {
    construct: ScoredConstruct,
    scored: bool,
    pos: usize,
}

/// Anchors are matched without nesting: a closer takes the first opener since
/// the previous closer. The other tags nest.
fn closed_tag(
    open: &[OpenTag],
    source: &str,
    pos: usize,
    last_closer: usize,
) -> Option<(usize, usize)> {
    let closes = |tag: &OpenTag| tag.construct.match_closer_at(source, pos);
    let innermost = open.iter().rposition(|tag| closes(tag).is_some())?;
    let slot = if open[innermost].construct == ScoredConstruct::Anchor {
        let is_anchor = |tag: &OpenTag| tag.construct == ScoredConstruct::Anchor;
        open.iter()
            .position(|tag| is_anchor(tag) && tag.pos >= last_closer)
            .or_else(|| open.iter().position(is_anchor))
            .unwrap_or(innermost)
    } else {
        innermost
    };
    Some((slot, closes(&open[slot])?))
}

/// Live turns `[[a_]]`, `[[span_]]` and `[[ul_]]` into tokens before it reads
/// table and definition lines, and drops the line breaks on both sides of the
/// opener and of its closer. A line whose break is dropped runs on into the
/// next one. The line rules need a line break at the end, so a run that reaches
/// the end of the page without one stays literal.
pub(crate) fn line_run_loses_its_end(
    source: &str,
    start: usize,
    constructs: &[ScoredConstruct],
    continues: impl Fn(&str) -> bool,
) -> bool {
    let bytes = source.as_bytes();
    let mut last_closers: Vec<Option<Option<usize>>> = vec![None; constructs.len()];
    let mut opener_at = |pos: usize| {
        constructs.iter().enumerate().find_map(|(slot, construct)| {
            let (scored, end) = construct.match_opener_at(source, pos)?;
            let last =
                *last_closers[slot].get_or_insert_with(|| construct.last_closer(source));
            last.is_some_and(|closer| closer >= end)
                .then_some((*construct, scored, end))
        })
    };
    let mut open: Vec<OpenTag> = Vec::new();
    let mut last_closer = start;
    let mut pos = start;
    let mut after_scored_tag = false;
    while let Some(&byte) = bytes.get(pos) {
        if byte == b'[' {
            if source[pos..].starts_with("[[iframe") {
                return false;
            }
            if let Some((construct, scored, end)) = opener_at(pos) {
                open.push(OpenTag {
                    construct,
                    scored,
                    pos,
                });
                after_scored_tag = scored;
                pos = end;
                continue;
            }
            if let Some((slot, end)) = closed_tag(&open, source, pos, last_closer) {
                after_scored_tag = open.remove(slot).scored;
                last_closer = pos;
                pos = end;
                continue;
            }
        }
        if byte != b'\n' {
            after_scored_tag = false;
            pos += 1;
            continue;
        }
        let next = bytes[pos..]
            .iter()
            .position(|byte| !byte.is_ascii_whitespace())
            .map_or(bytes.len(), |offset| pos + offset);
        let dropped = after_scored_tag
            || opener_at(next).is_some_and(|(_, scored, _)| scored)
            || closed_tag(&open, source, next, last_closer)
                .is_some_and(|(slot, _)| open[slot].scored);
        if dropped {
            pos = next;
        } else if continues(&source[pos + 1..]) {
            pos += 1;
        } else {
            return false;
        }
    }
    after_scored_tag
}

/// The break after a scored closer is dropped, so the next line starts beside
/// the closer and no line rule can match there.
pub(crate) fn line_joins_scored_closer(source: &str, start: usize) -> bool {
    let before = source[..start].trim_ascii_end();
    let Some(closer) = before.rfind("[[/") else {
        return false;
    };
    let Some(construct) = [ScoredConstruct::Anchor, ScoredConstruct::Span]
        .into_iter()
        .find(|construct| {
            construct.match_closer_at(source, closer) == Some(before.len())
        })
    else {
        return false;
    };
    let mut opener = None;
    for (pos, _) in source[..closer].rmatch_indices("[[") {
        if construct.match_closer_at(source, pos).is_some() {
            break;
        }
        if let Some(found) = construct.match_opener_at(source, pos) {
            opener = Some(found);
            if construct == ScoredConstruct::Span {
                break;
            }
        }
    }
    source[before.len()..start].contains('\n')
        && opener.is_some_and(|(scored, end)| {
            scored
                && source
                    .get(end..closer)
                    .is_some_and(|body| body.contains("\n\n"))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_scored_and_unscored_openers_and_closers() {
        let src = "[[A_ class=\"x\"]]body[[/a]] [[div]]x[[/DIV]]";
        assert_eq!(
            ScoredConstruct::Anchor.match_opener_at(src, 0),
            Some((true, 16))
        );
        assert_eq!(ScoredConstruct::Anchor.match_closer_at(src, 20), Some(26));
        assert_eq!(
            ScoredConstruct::Div.match_opener_at(src, 27),
            Some((false, 34))
        );
        assert_eq!(ScoredConstruct::Div.match_closer_at(src, 35), Some(43));
        assert_eq!(ScoredConstruct::Anchor.match_opener_at("[[ab]]", 0), None);
    }

    #[test]
    fn rejects_mid_utf8_offset() {
        let src = "あ[[div_]]";
        assert_eq!(ScoredConstruct::Div.match_opener_at(src, 1), None);
        assert_eq!(
            ScoredConstruct::Div.match_opener_at(src, 3),
            Some((true, 11))
        );
    }
}

#[cfg(test)]
mod targeted_scored_tests {
    use super::*;

    #[test]
    fn scored_construct_size_tag_and_non_bracket_opener() {
        assert_eq!(ScoredConstruct::Size.tag_name(), "size");
        assert_eq!(ScoredConstruct::Size.match_opener_at("x", 0), None);
        assert_eq!(
            ScoredConstruct::Size.match_opener_at("[[size]]", 0),
            Some((false, 8))
        );
    }
}
