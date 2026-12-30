/*
 * text.rs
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

use crate::parsing::ExtractedToken;

/// Wrapper for the input string that was tokenized.
///
/// This structure does not expose the internal string (preventing weird ad-hoc
/// or hack parsing), but permits joining adjacent `ExtractedToken` string slices
/// by selecting from the original text source.
#[derive(Debug, Copy, Clone)]
pub struct FullText<'t> {
    text: &'t str,
}

impl<'t> FullText<'t> {
    #[inline]
    pub fn new(text: &'t str) -> Self {
        FullText { text }
    }

    #[inline]
    #[doc(hidden)]
    pub(crate) fn inner(&self) -> &'t str {
        self.text
    }

    /// Slices from the given start to end token.
    ///
    /// This is performed inclusively, capturing both tokens on each side,
    /// and all the tokens which lie in the middle.
    ///
    /// # Panics
    /// If the ending token does not come after the first, or if
    /// the slices specified are out of range for the string (unlikely),
    /// this function will panic.
    pub fn slice(
        &self,
        start_token: &ExtractedToken,
        end_token: &ExtractedToken,
    ) -> &'t str {
        let start = start_token.span.start;
        let end = end_token.span.end;
        self.slice_impl("full", start, end)
    }

    /// Slices from the given start, but before the end token.
    ///
    /// This is performed exclusively, capturing the full starting token,
    /// but terminating at the start of the end token (capturing none of it).
    ///
    /// This function is provided specifically because it easier to bump
    /// the start token should you wish to exclude it, but doing so
    /// for the end token is not trivial while observing lifetime safety rules.
    ///
    /// # Panics
    /// If the ending token does not come after the first, or if
    /// the slices specified are out of range for the string (unlikely),
    /// this function will panic.
    pub fn slice_partial(
        &self,
        start_token: &ExtractedToken,
        end_token: &ExtractedToken,
    ) -> &'t str {
        let start = start_token.span.start;
        let end = end_token.span.start;
        self.slice_impl("partial", start, end)
    }

    /// Slices an arbitrary byte range of the full text.
    pub fn slice_range(&self, start: usize, end: usize) -> &'t str {
        self.slice_impl("range", start, end)
    }

    fn slice_impl(&self, slice_kind: &'static str, start: usize, end: usize) -> &'t str {
        debug!("Extracting {slice_kind} slice ({start}-{end}) from full text");

        if start > end {
            panic!("Starting index is later than the ending index: {start} > {end}");
        }

        &self.text[start..end]
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.text.len()
    }
}

#[test]
fn slice() {
    use crate::parsing::Token;

    let text = "Apple banana!";
    let full_text = FullText::new(text);

    macro_rules! range {
        ($span:expr) => {
            &ExtractedToken {
                token: Token::Other,
                slice: &text[$span],
                span: $span,
            }
        };
    }

    {
        let slice = full_text.slice(range!(0..1), range!(4..5));
        assert_eq!(slice, "Apple", "Full slice didn't match expected");
    }

    {
        let slice = full_text.slice_partial(range!(6..9), range!(12..13));
        assert_eq!(slice, "banana", "Partial slice didn't match expected");
    }
}

#[test]
#[should_panic]
fn slice_invalid() {
    use crate::parsing::Token;

    let text = "Durian...";
    let full_text = FullText::new(text);

    macro_rules! range {
        ($span:expr) => {
            &ExtractedToken {
                token: Token::Other,
                slice: &text[$span],
                span: $span,
            }
        };
    }

    let _ = full_text.slice(range!(6..7), range!(0..1));
}

#[test]
#[should_panic]
fn slice_partial_invalid() {
    use crate::parsing::Token;

    let text = "Eggplant!";
    let full_text = FullText::new(text);

    macro_rules! range {
        ($span:expr) => {
            &ExtractedToken {
                token: Token::Other,
                slice: &text[$span],
                span: $span,
            }
        };
    }

    let _ = full_text.slice_partial(range!(8..9), range!(2..4));
}

pub(crate) fn contains_ascii_case_insensitive(haystack: &str, needle: &str) -> bool {
    find_ascii_case_insensitive(haystack.as_bytes(), needle.as_bytes(), 0).is_some()
}

pub(crate) fn find_ascii_case_insensitive(
    haystack: &[u8],
    needle: &[u8],
    from: usize,
) -> Option<usize> {
    let (&first, rest) = needle.split_first()?;
    let mut cursor = from;
    loop {
        if cursor + needle.len() > haystack.len() {
            return None;
        }
        let window = &haystack[cursor..];
        let found = if first.is_ascii_alphabetic() {
            memchr::memchr2(
                first.to_ascii_lowercase(),
                first.to_ascii_uppercase(),
                window,
            )
        } else {
            memchr::memchr(first, window)
        }?;
        let pos = cursor + found;
        if pos + needle.len() > haystack.len() {
            return None;
        }
        if haystack[pos + 1..pos + needle.len()].eq_ignore_ascii_case(rest) {
            return Some(pos);
        }
        cursor = pos + 1;
    }
}

pub(crate) fn find_double_left_bracket(text: &str, from: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut pos = from;
    while pos < bytes.len() {
        let found = memchr::memchr(b'[', &bytes[pos..])? + pos;
        if bytes.get(found + 1) == Some(&b'[') {
            return Some(found);
        }
        pos = found + 1;
    }
    None
}

#[test]
fn find_double_left_bracket_covers_pair_single_overlap_and_absent() {
    assert_eq!(find_double_left_bracket("[[x", 0), Some(0));
    assert_eq!(find_double_left_bracket("ab[[x", 0), Some(2));
    assert_eq!(find_double_left_bracket("a[b]c", 0), None);
    assert_eq!(find_double_left_bracket("ab[[", 0), Some(2));
    assert_eq!(find_double_left_bracket("ab[", 0), None);
    assert_eq!(find_double_left_bracket("[[[x", 0), Some(0));
    assert_eq!(find_double_left_bracket("[[a[[", 1), Some(3));
    assert_eq!(find_double_left_bracket("", 0), None);
    assert_eq!(find_double_left_bracket("[[", 2), None);
}

#[test]
fn find_ascii_case_insensitive_matches_alphabetic_needle_in_either_case() {
    assert_eq!(find_ascii_case_insensitive(b"xxAbC", b"abc", 0), Some(2));
    assert_eq!(find_ascii_case_insensitive(b"aXaBc", b"ABC", 0), Some(2));
    assert_eq!(find_ascii_case_insensitive(b"xyz", b"abc", 0), None);
    assert!(contains_ascii_case_insensitive("xxAbC", "abc"));
}
