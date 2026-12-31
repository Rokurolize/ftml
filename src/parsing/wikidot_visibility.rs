/*
 * parsing/wikidot_visibility.rs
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

use crate::tree::{ContainerType, Element, PartialElement};

/// Whether a trimmed line is a Wikidot horizontal rule (`----` or longer).
pub(crate) fn is_wikidot_hr_line(line: &str) -> bool {
    line.len() >= 4 && line.bytes().all(|b| b == b'-')
}

/// Whether a trimmed line is a Wikidot clear-float (`~~~~`, `~~~~<`, `~~~~>`).
pub(crate) fn is_wikidot_clear_float_line(line: &str) -> bool {
    let tilde_part = line
        .strip_suffix('<')
        .or_else(|| line.strip_suffix('>'))
        .unwrap_or(line);
    tilde_part.len() >= 4 && tilde_part.bytes().all(|b| b == b'~')
}

/// Whether a trimmed line is a Wikidot void/structural block line (`----`, `~~~~`, `[[toc]]`, `[[footnoteblock]]`).
pub(crate) fn is_wikidot_void_block_line(line: &str) -> bool {
    if is_wikidot_hr_line(line) || is_wikidot_clear_float_line(line) {
        return true;
    }
    if let Some(inner) = line.strip_prefix("[[").and_then(|s| s.strip_suffix("]]"))
        && !inner.contains("]]")
    {
        let lowered = inner.to_ascii_lowercase();
        for prefix in ["toc", "f<toc", "f>toc", "footnoteblock"] {
            if let Some(after) = lowered.strip_prefix(prefix)
                && (after.is_empty() || after.starts_with(' '))
            {
                return true;
            }
        }
    }
    false
}

/// Whether `element` produces no visible rendered output in Wikidot control-only pruning.
pub(crate) fn wikidot_element_has_no_visible_output(element: &Element<'_>) -> bool {
    match element {
        Element::Text(text) => text
            .bytes()
            .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n')),
        Element::Raw(raw) => raw.is_empty(),
        Element::Delayed(delayed) => delayed.is_discarded_control_boundary(),
        Element::Partial(
            PartialElement::InlineSpanOpen(..)
            | PartialElement::InlineSpanClose(_)
            | PartialElement::InlineSizeOpen(..)
            | PartialElement::InlineSizeClose(_)
            | PartialElement::WikidotEmptyInlineOwner
            | PartialElement::WikidotEmptyRawSpan,
        ) => true,
        Element::Container(container)
            if matches!(
                container.ctype(),
                ContainerType::Paragraph | ContainerType::Span | ContainerType::Size
            ) =>
        {
            container
                .elements()
                .iter()
                .all(wikidot_element_has_no_visible_output)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;

    #[test]
    fn recognizes_void_and_clear_float_lines() {
        assert!(is_wikidot_hr_line("----"));
        assert!(!is_wikidot_hr_line("---"));
        assert!(is_wikidot_clear_float_line("~~~~"));
        assert!(is_wikidot_clear_float_line("~~~~<"));
        assert!(is_wikidot_clear_float_line("~~~~>"));
        assert!(is_wikidot_void_block_line("[[TOC]]"));
        assert!(is_wikidot_void_block_line("[[f<toc]]"));
        assert!(is_wikidot_void_block_line(
            "[[footnoteblock title=\"Notes\"]]"
        ));
        assert!(!is_wikidot_void_block_line("[[div]]"));
    }

    #[test]
    fn detects_invisible_elements() {
        assert!(wikidot_element_has_no_visible_output(&Element::Text(
            Cow::Borrowed(" \t\n")
        )));
        assert!(!wikidot_element_has_no_visible_output(&Element::Text(
            Cow::Borrowed("x")
        )));
        assert!(wikidot_element_has_no_visible_output(&Element::Raw(
            Cow::Borrowed("")
        )));
        assert!(wikidot_element_has_no_visible_output(&Element::Partial(
            PartialElement::WikidotEmptyInlineOwner
        )));
    }
}
