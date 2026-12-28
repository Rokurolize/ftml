//! Pairing of `[[span]]` tags across footnotes.
//!
//! Wikidot moves footnote bodies to the end of the page before it pairs
//! `[[span]]` tags, so an unclosed span on the page takes a closer from a
//! footnote body.

use std::collections::BTreeSet;
use std::ops::Range;

const FOOTNOTE_OPEN: &str = "[[footnote]]";
const FOOTNOTE_CLOSE: &str = "[[/footnote]]";
const SPAN_OPEN: &str = "[[span";
const SPAN_CLOSE: &str = "[[/span]]";

#[derive(Debug, Default)]
pub(crate) struct FootnoteSpanPlan {
    page_heads: BTreeSet<usize>,
    borrowing_heads: BTreeSet<usize>,
    literal_heads: BTreeSet<usize>,
    lent_closers: BTreeSet<usize>,
}

#[derive(Debug, Clone, Copy)]
struct SpanTag {
    byte: usize,
    opens: bool,
    in_footnote: bool,
}

impl FootnoteSpanPlan {
    pub(crate) fn pairs_page_head(&self, byte: usize) -> bool {
        self.page_heads.contains(&byte)
    }

    pub(crate) fn borrows_closer(&self, byte: usize) -> bool {
        self.borrowing_heads.contains(&byte)
    }

    pub(crate) fn keeps_head_literal(&self, byte: usize) -> bool {
        self.literal_heads.contains(&byte)
    }

    pub(crate) fn lends_closer(&self, byte: usize) -> bool {
        self.lent_closers.contains(&byte)
    }

    /// A borrowing span must hold a nested page span: closing the nested one
    /// drops the borrower from tidy's inline stack, so it ends with its own block
    /// instead of being reopened down to the footnote list. Others have no plan.
    pub(crate) fn new(lowered: &str, is_literal: impl Fn(usize) -> bool) -> Self {
        if !lowered.contains(FOOTNOTE_OPEN)
            || !lowered.contains(SPAN_CLOSE)
            || lowered.contains("[[footnoteblock")
        {
            return Self::default();
        }
        let footnotes = footnote_bodies(lowered);
        let mut tags = span_tags(lowered, &footnotes);
        tags.retain(|tag| !is_literal(tag.byte));
        tags.sort_by_key(|tag| tag.in_footnote);

        let last_page_closer = tags
            .iter()
            .rev()
            .find(|tag| !tag.opens && !tag.in_footnote)
            .map(|tag| tag.byte);
        let mut closers_ahead = tags.iter().filter(|tag| !tag.opens).count();
        let mut open: Vec<SpanTag> = Vec::new();
        let mut plan = Self::default();
        for tag in tags {
            if !tag.opens {
                closers_ahead -= 1;
                if let Some(head) = open.pop()
                    && tag.in_footnote
                    && !head.in_footnote
                {
                    if last_page_closer.is_none_or(|closer| closer < head.byte) {
                        return Self::default();
                    }
                    plan.borrowing_heads.insert(head.byte);
                    plan.lent_closers.insert(tag.byte);
                }
            } else if closers_ahead > open.len() {
                open.push(tag);
                if !tag.in_footnote {
                    plan.page_heads.insert(tag.byte);
                }
            } else if tag.in_footnote {
                plan.literal_heads.insert(tag.byte);
            }
        }
        if plan.lent_closers.is_empty() {
            return Self::default();
        }
        plan
    }
}

fn footnote_bodies(lowered: &str) -> Vec<Range<usize>> {
    let mut bodies = Vec::new();
    let mut cursor = 0;
    while let Some(open) = lowered[cursor..].find(FOOTNOTE_OPEN) {
        let start = cursor + open + FOOTNOTE_OPEN.len();
        let Some(length) = lowered[start..].find(FOOTNOTE_CLOSE) else {
            break;
        };
        bodies.push(start..start + length);
        cursor = start + length + FOOTNOTE_CLOSE.len();
    }
    bodies
}

fn span_tags(lowered: &str, footnotes: &[Range<usize>]) -> Vec<SpanTag> {
    let mut tags = Vec::new();
    let mut cursor = 0;
    while let Some(offset) = lowered[cursor..].find("[[") {
        let byte = cursor + offset;
        let rest = &lowered[byte..];
        let head = span_head_length(rest);
        cursor = byte + head.unwrap_or(1);
        if head.is_some() || rest.starts_with(SPAN_CLOSE) {
            tags.push(SpanTag {
                byte,
                opens: head.is_some(),
                in_footnote: crate::preproc::index_in_ranges(footnotes, byte),
            });
        }
    }
    tags
}

fn span_head_length(rest: &str) -> Option<usize> {
    let head = rest.strip_prefix(SPAN_OPEN)?;
    let head = head.strip_prefix('_').unwrap_or(head);
    let (attributes, after) = head.split_once("]]")?;
    let opens = attributes.is_empty()
        || !attributes.contains(']')
            && attributes.len() > 1
            && attributes.starts_with([' ', '\t', '\n']);
    opens.then_some(rest.len() - after.len())
}

#[cfg(test)]
mod tests {
    use super::FootnoteSpanPlan;

    fn plan(source: &str) -> FootnoteSpanPlan {
        FootnoteSpanPlan::new(source, |_| false)
    }

    #[test]
    fn unclosed_page_span_borrows_a_footnote_closer() {
        let source = "a [[footnote]][[span class=\"x\"]]n[[/span]][[/footnote]]\n* [[span_]]b[[span =]]c[[/span]]";
        let plan = plan(source);
        let outer = source.find("[[span_]]").unwrap();
        let inner = source.find("[[span =]]").unwrap();
        assert!(plan.pairs_page_head(outer) && plan.borrows_closer(outer));
        assert!(plan.pairs_page_head(inner) && !plan.borrows_closer(inner));
        assert!(plan.keeps_head_literal(source.find("[[span class").unwrap()));
        assert!(plan.lends_closer(source.find("[[/span]]").unwrap()));
    }

    #[test]
    fn head_swallows_the_closer_written_inside_it() {
        let source =
            "[[footnote]]n[[/span]][[/footnote]][[span [[/span]]b[[span]]c[[/span]]";
        assert!(plan(source).borrows_closer(source.find("[[span ").unwrap()));
    }

    #[test]
    fn plan_is_empty_without_a_supported_crossing_pair() {
        for source in [
            "[[span]]a[[/span]]",
            "a [[footnote]][[span]]n[[/span]][[/footnote]]\n* [[span]]b[[/span]]",
            "a [[footnote]]n[[/span]][[/footnote]]\n[[span]]b",
            "a [[footnote]]n[[/footnote]]\n* [[span]]b[[/span]] [[footnote]]c",
            "a [[footnote]]n[[/span]][[/footnote]]\n[[footnoteblock]]\n[[span]]b[[span]]c[[/span]]",
        ] {
            let plan = plan(source);
            assert!(plan.page_heads.is_empty(), "{source}");
            assert!(plan.lent_closers.is_empty(), "{source}");
        }
    }
}
