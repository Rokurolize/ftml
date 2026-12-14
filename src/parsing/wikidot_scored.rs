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

/// Whether `tag` is one of the Wikidot block/inline tag names that supports `_` scoring.
pub(crate) fn is_scored_tag_name(tag: &str) -> bool {
    tag.eq_ignore_ascii_case("a")
        || tag.eq_ignore_ascii_case("div")
        || tag.eq_ignore_ascii_case("table")
        || tag.eq_ignore_ascii_case("ul")
        || tag.eq_ignore_ascii_case("ol")
        || tag.eq_ignore_ascii_case("span")
        || tag.eq_ignore_ascii_case("size")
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
