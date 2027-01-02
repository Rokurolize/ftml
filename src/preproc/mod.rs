/*
 * preproc/mod.rs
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

pub mod typography;
pub mod whitespace;

mod block_heads;
mod comments;
mod compatibility;
mod modulepre;
pub(crate) mod parser_functions;

pub(crate) use self::comments::{
    comment_has_raw_escape, has_comment_interrupted_iftags_opener,
    substitute_wikidot_after_iftags as substitute_wikidot_comments_after_iftags,
};
pub(crate) use self::compatibility::{
    WIKIDOT_CROSSED_BARE_CELL_PREFIX, WIKIDOT_CROSSED_BARE_TAIL_SENTINEL,
    WIKIDOT_CROSSED_HEADING_CLOSE_SENTINEL, WIKIDOT_CROSSED_LIST_BREAK_SENTINEL,
    WIKIDOT_CROSSED_OL_OPEN_SENTINEL, WIKIDOT_CROSSED_OL_TAIL_SENTINEL,
    WIKIDOT_TABLE_SPLIT_FOOTNOTEBLOCK_SENTINEL, WikidotCrossedCloseSentinel,
    quote_depth_and_body, wikidot_enclosing_div_state_before,
    wikidot_outer_div_still_open_at_collapsible_close_with_enclosure,
};
pub(crate) use self::parser_functions::{
    LiteralRegionIndex, wikidot_earlier_literal_ranges, wikidot_form_block_end,
    wikidot_line_ended_block_closers, wikidot_module_name_range,
};

pub(crate) fn substitute_wikidot_post_iftags(
    text: &mut String,
    enable_html_blocks: bool,
) {
    if text.contains("[!--") {
        comments::substitute_wikidot_after_iftags(text);
    }
    if text.contains("\\\n") {
        whitespace::join_continued_lines_wikidot(text);
    }
    block_heads::canonicalize(text);
    compatibility::substitute_for_layout(text, true, enable_html_blocks);
    compatibility::substitute_wikidot(text);
    compatibility::inject_wikidot_footnote_block_lines(text);
    compatibility::split_wikidot_bibliography_footnoteblock(text);
    comments::keep_markers_from_closing_comments(text);
    typography::substitute_wikidot_after_iftags(text);
}
pub use self::parser_functions::{
    WikidotParserFunctionOptions, WikidotZeroOperatorPolicy,
    resolve_wikidot_parser_functions, resolve_wikidot_parser_functions_with_options,
};

pub(crate) fn index_in_ranges(ranges: &[std::ops::Range<usize>], index: usize) -> bool {
    let candidate = ranges.partition_point(|range| range.end <= index);
    ranges
        .get(candidate)
        .is_some_and(|range| range.start <= index)
}

pub(crate) fn range_crosses_seam(
    range: &std::ops::Range<usize>,
    seams: &[usize],
) -> bool {
    let candidate = seams.partition_point(|seam| *seam <= range.start);
    seams.get(candidate).is_some_and(|seam| *seam < range.end)
}

pub(crate) fn merge_sorted_ranges(
    mut ranges: Vec<std::ops::Range<usize>>,
) -> Vec<std::ops::Range<usize>> {
    ranges.sort_unstable_by_key(|range| (range.start, range.end));
    let mut merged: Vec<std::ops::Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        if let Some(previous) = merged.last_mut()
            && range.start <= previous.end
        {
            previous.end = previous.end.max(range.end);
        } else {
            merged.push(range);
        }
    }
    merged
}

#[cfg(test)]
mod test;

use crate::layout::Layout;
use regex::Regex;

#[derive(Debug)]
pub enum Replacer {
    RegexReplace {
        regex: Regex,
        replacement: &'static str,
    },

    RegexSurround {
        regex: Regex,
        begin: &'static str,
        end: &'static str,
    },
}

impl Replacer {
    fn regex(&self) -> &Regex {
        match self {
            Replacer::RegexReplace { regex, .. }
            | Replacer::RegexSurround { regex, .. } => regex,
        }
    }

    fn replace(&self, text: &mut String, buffer: &mut String) {
        use self::Replacer::*;

        match *self {
            RegexReplace {
                ref regex,
                replacement,
            } => {
                trace!(
                    "Running regex regular expression replacement (pattern {}, replacement {})",
                    regex.as_str(),
                    replacement,
                );

                let mut offset = 0;
                let Some(mut capture) = regex.captures_at(text, offset) else {
                    return;
                };

                buffer.clear();
                buffer.reserve(text.len());
                let mut last_copied = 0;

                loop {
                    let mtch = capture
                        .name("repl")
                        .unwrap_or_else(|| capture.get(0).unwrap());

                    debug_assert!(mtch.start() < mtch.end());

                    buffer.push_str(&text[last_copied..mtch.start()]);
                    buffer.push_str(replacement);

                    last_copied = mtch.end();
                    offset = mtch.end();

                    let Some(next_capture) = regex.captures_at(text, offset) else {
                        break;
                    };
                    capture = next_capture;
                }

                buffer.push_str(&text[last_copied..]);
                std::mem::swap(text, buffer);
            }
            RegexSurround {
                ref regex,
                begin,
                end,
            } => {
                trace!(
                    "Running surround regular expression capture replacement (pattern {}, begin {}, end {})",
                    regex.as_str(),
                    begin,
                    end,
                );

                let mut offset = 0;
                let Some(mut capture) = regex.captures_at(text, offset) else {
                    return;
                };

                buffer.clear();
                buffer.reserve(text.len());
                let mut last_copied = 0;

                loop {
                    let mtch = capture
                        .get(1)
                        .expect("Regular expression lacks a content group");

                    let full_mtch = capture
                        .get(0)
                        .expect("Regular expression lacks a full match");

                    debug_assert!(full_mtch.start() < full_mtch.end());

                    buffer.push_str(&text[last_copied..full_mtch.start()]);
                    buffer.push_str(begin);
                    buffer.push_str(mtch.as_str());
                    buffer.push_str(end);

                    last_copied = full_mtch.end();
                    offset = full_mtch.end();

                    let Some(next_capture) = regex.captures_at(text, offset) else {
                        break;
                    };
                    capture = next_capture;
                }

                buffer.push_str(&text[last_copied..]);
                std::mem::swap(text, buffer);
            }
        }
    }
}

/// Run the preprocessor on the given wikitext, which is modified in-place.
///
/// The following modifications are performed:
/// * Resolve context-free Wikidot parser functions
/// * Replacing DOS and legacy Mac newlines
/// * Trimming whitespace lines
/// * Concatenating lines that end with backslashes
/// * Convert tabs to four spaces
/// * Wikidot typography transformations
///
/// This call always succeeds. The return value designates where issues occurred
/// to allow programmatic determination of where things were not as expected.
#[track_caller]
pub fn preprocess(text: &mut String) {
    preprocess_internal(text, false, true);
}

#[track_caller]
pub fn preprocess_for_layout(text: &mut String, layout: Layout) {
    preprocess_internal(text, layout.legacy(), true);
}

/// Preprocess for a layout whose parse will run with the given HTML-block
/// setting. When HTML blocks are disabled (page and module previews), the
/// paragraph break inserted before a line-start `[[html]]` opener is skipped:
/// the block text stays literal, so the break would split one literal
/// paragraph into two.
#[track_caller]
pub fn preprocess_for_layout_with_html_blocks(
    text: &mut String,
    layout: Layout,
    enable_html_blocks: bool,
) {
    preprocess_internal(text, layout.legacy(), enable_html_blocks);
}

fn preprocess_internal(
    text: &mut String,
    wikidot_compatibility: bool,
    enable_html_blocks: bool,
) {
    crate::work::observe_input(text.len());
    debug!("Beginning preprocessing of text ({} bytes)", text.len());
    if wikidot_compatibility {
        whitespace::normalize_line_endings(text);
        modulepre::rewrite(text);
        whitespace::note_document_leading_whitespace_trim_from_source(text);
        whitespace::remove_wikidot_space_before_footnote(text);
        whitespace::preserve_wikidot_document_indentation_barrier(text);
        whitespace::expose_wikidot_replacement_markers(text);
        whitespace::preserve_wikidot_terminal_backslash_run(text);
        whitespace::collapse_wikidot_whitespace_only_lines(text);
        if crate::work::exhaustion().is_some() {
            return;
        }
        parser_functions::substitute_wikidot(text);
        whitespace::drop_wikidot_lone_terminal_backslash(text);
        let ends_in_line = !text.ends_with('\n');
        if crate::work::exhaustion().is_some() {
            return;
        }
        comments::substitute_wikidot(text);
        let body = text.trim_end_matches('\n');
        let keep_final_blank_line = ends_in_line
            && text.len() - body.len() >= 2
            && ["[[/ul]]", "[[/ol]]"].iter().any(|end| body.ends_with(end));
        whitespace::substitute_wikidot_after_parser_functions(text);
        if keep_final_blank_line {
            text.push_str("\n\n");
        }
        block_heads::canonicalize(text);
    } else {
        parser_functions::substitute(text);
        whitespace::substitute(text);
    }
    if crate::work::exhaustion().is_some() {
        return;
    }
    compatibility::substitute_for_layout(text, wikidot_compatibility, enable_html_blocks);
    if wikidot_compatibility {
        compatibility::substitute_wikidot(text);
        compatibility::inject_wikidot_footnote_block_lines(text);
        compatibility::split_wikidot_bibliography_footnoteblock(text);
        comments::keep_markers_from_closing_comments(text);
        if crate::work::exhaustion().is_some() {
            return;
        }
        typography::substitute_wikidot_deferring_conditionals(text);
        whitespace::filter_characters(text, true);
        if text.contains(parser_functions::WIKIDOT_TRUNCATED_UTF8_SENTINEL) {
            *text = text.replace(
                parser_functions::WIKIDOT_TRUNCATED_UTF8_SENTINEL,
                "\u{fffd}",
            );
        }
        if text.contains(['\u{fffe}', '\u{ffff}']) {
            *text = text.replace(['\u{fffe}', '\u{ffff}'], "\u{fffd}");
        }
    } else {
        typography::substitute(text);
    }
    debug!("Finished preprocessing of text ({} bytes)", text.len());
}

#[test]
fn fn_type() {
    type SubstituteFn = fn(&mut String);

    let _: SubstituteFn = whitespace::substitute;
    let _: SubstituteFn = typography::substitute;
}

#[test]
fn replacement_marker_compatibility_is_wikidot_layout_only() {
    let mut wikidot = "a\u{fffd}".to_owned();
    let mut wikijump = wikidot.clone();

    preprocess_for_layout(&mut wikidot, Layout::Wikidot);
    preprocess_for_layout(&mut wikijump, Layout::Wikijump);

    assert_eq!(wikidot, "a2");
    assert_eq!(wikijump, "a\u{fffd}");

    let mut wikidot_terminal = "a\u{fffd}\\".to_owned();
    preprocess_for_layout(&mut wikidot_terminal, Layout::Wikidot);
    assert_eq!(wikidot_terminal, "a1\u{fffd}\\");
}

#[cfg(feature = "html")]
#[test]
fn wikidot_preproc_crlf_comments_and_parser_functions_match_php() {
    fn render_wikidot(source: &str) -> String {
        let page_info = crate::data::PageInfo::dummy();
        let settings = crate::settings::WikitextSettings::from_mode(
            crate::settings::WikitextMode::Page,
            Layout::Wikidot,
        );
        let mut text = source.to_owned();
        preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokenization = crate::tokenize(&text);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        crate::render::Render::render(
            &crate::render::html::HtmlRender,
            &tree,
            &page_info,
            &settings,
        )
        .body
    }

    assert_eq!(render_wikidot("\r\n + Heading"), "<p>+ Heading</p>");
    assert_eq!(render_wikidot("\r + Heading"), "<p>+ Heading</p>");
    assert_eq!(render_wikidot("\r\n * item"), "<p>* item</p>");
    assert_eq!(render_wikidot("\r\n ----"), "<p>&#8212;&#8212;</p>");
    assert_eq!(render_wikidot("\r\n > quote"), "<p>&gt; quote</p>");
    assert_eq!(render_wikidot("  \r\n + Heading"), "<p>+ Heading</p>");
    assert_eq!(render_wikidot("[!-- c --]\r + Heading"), "<p>+ Heading</p>");
    assert_eq!(
        render_wikidot("[[#expr 1 [!-- c --] + 1]]"),
        "<p>syntax error near ``</p>",
    );
    assert_eq!(
        render_wikidot("[[#ifexpr 1 [!-- c --] == 1 | yes | no]]"),
        "<p>syntax error near ``</p>",
    );
    assert_eq!(render_wikidot("[!-- [[#expr 1 + 1]] --]"), "");
    assert_eq!(
        render_wikidot("[!-- [[#if aroace | --] | ]]OMEGA_TRUE[!-- --]"),
        "<p>OMEGA_TRUE</p>",
    );
    assert_eq!(
        render_wikidot("<code>[!-- c --]</code>"),
        "<p>&lt;code&gt;&lt;/code&gt;</p>"
    );
    assert_eq!(
        render_wikidot("<code>a -- b</code>"),
        "<p>&lt;code&gt;a &#8212; b&lt;/code&gt;</p>"
    );
}

#[cfg(feature = "html")]
#[test]
fn wikidot_exposed_raw_escape_ordinals_do_not_trigger_number_typography() {
    fn render_wikidot(source: &str) -> String {
        let page_info = crate::data::PageInfo::dummy();
        let settings = crate::settings::WikitextSettings::from_mode(
            crate::settings::WikitextMode::Page,
            Layout::Wikidot,
        );
        let mut text = source.to_owned();
        preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokenization = crate::tokenize(&text);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        crate::render::Render::render(
            &crate::render::html::HtmlRender,
            &tree,
            &page_info,
            &settings,
        )
        .body
    }

    let matrix = concat!(
        "A\u{fffd}@@a@@x\u{fffd}@@b@@R\n\n",
        "B\u{fffd}@@a@@\u{fffd}@@b@@R\n\n",
        "C\u{fffd}@@a@@ \u{fffd}@@b@@R\n\n",
        "D\u{fffd}@@a@@xx@@b@@R\n\n",
        "E\u{fffd}@@a@@\u{fffd}x@@b@@R\n\n",
        "F\u{fffd}@@a@@\u{fffd}@@b@@\u{fffd}@@c@@R\n\n",
        "G\u{fffd}@@a@@x\u{fffd}@@b@@y\u{fffd}@@c@@R",
    );
    let expected_matrix = concat!(
        "<p>A1x2R</p>",
        "<p>B3<span style=\"white-space: pre-wrap;\">b</span>R</p>",
        "<p>C5 6R</p>",
        "<p>D7xx<span style=\"white-space: pre-wrap;\">b</span>R</p>",
        "<p>E9x<span style=\"white-space: pre-wrap;\">b</span>R</p>",
        "<p>F11<span style=\"white-space: pre-wrap;\">b</span>13R</p>",
        "<p>G14x15y16R</p>",
    );
    assert_eq!(render_wikidot(matrix), expected_matrix);

    let angle = concat!(
        "H\u{fffd}@<h>@R\n\n",
        "I@<h>@\u{fffd}@<i>@R\n\n",
        "J@@a@@\u{fffd}@<h>@R\n\n",
        "K@<h>@\u{fffd}@@a@@R",
    );
    let expected_angle = concat!(
        "<p>H1R</p>",
        "<p>I<span style=\"white-space: pre-wrap;\">h</span>3R</p>",
        "<p>J<span style=\"white-space: pre-wrap;\">a</span>4R</p>",
        "<p>K<span style=\"white-space: pre-wrap;\">h</span>7R</p>",
    );
    assert_eq!(render_wikidot(angle), expected_angle);

    // Controls: exposed ordinals next to literal digits/units keep ASCII space,
    // while literal adjacent digits still get typography NBSP (`&#160;`).
    assert_eq!(render_wikidot("C\u{fffd}@@a@@ 6R"), "<p>C1 6R</p>");
    assert_eq!(render_wikidot("C5 \u{fffd}@@b@@R"), "<p>C5 1R</p>");
    assert_eq!(render_wikidot("C\u{fffd}@@a@@ km"), "<p>C1 km</p>");
    assert_eq!(render_wikidot("C5 6R"), "<p>C5&#160;6R</p>");
}

#[test]
fn wikidot_preproc_ifexpr_preserves_third_newline_refcorr196_i455() {
    let cases = [
        (
            "i455-live-witness",
            "[[ul]]\n[[li]] a [[/li]]\n[[/ul]]\n\n\n\n[[#ifexpr 1]]\n: t : d\n[[/ifexpr]]",
            "[[ul]]\n[[li]] a [[/li]]\n[[/ul]]\n\n\n: t : d\n[[/ifexpr]]",
        ),
        (
            "i455-var-ifexpr-table",
            "[[ul]]\n[[li]] a [[/li]]\n[[/ul]]\n\n\n\n[[#ifexpr 1]]\n|| a || b ||\n[[/ifexpr]]",
            "[[ul]]\n[[li]] a [[/li]]\n[[/ul]]\n\n\n|| a || b ||\n[[/ifexpr]]",
        ),
        (
            "i455-var-ifexpr-prose",
            "[[ul]]\n[[li]] a [[/li]]\n[[/ul]]\n\n\n\n[[#ifexpr 1]]\nhello\n[[/ifexpr]]",
            "[[ul]]\n[[li]] a [[/li]]\n[[/ul]]\n\n\nhello\n[[/ifexpr]]",
        ),
        (
            "i455-ctrl-no-ifexpr",
            "[[ul]]\n[[li]] a [[/li]]\n[[/ul]]\n\n\n\n: t : d",
            "[[ul]]\n[[li]] a [[/li]]\n[[/ul]]\n\n: t : d",
        ),
    ];

    for (id, source, expected) in cases {
        let mut text = source.to_owned();
        preprocess_for_layout(&mut text, Layout::Wikidot);
        assert_eq!(text, expected, "refcorr196 #455 preproc case {id}");
    }
}

#[test]
fn replacer_helpers_cover_regex_replace_and_surround() {
    crate::test::logging::enable_trace_logging();
    let replace = Replacer::RegexReplace {
        regex: Regex::new("(?P<repl>a)").unwrap(),
        replacement: "x",
    };
    let mut text = "aba".to_owned();
    let mut buffer = String::new();
    replace.replace(&mut text, &mut buffer);
    assert_eq!(text, "xbx");

    let surround = Replacer::RegexSurround {
        regex: Regex::new("(b)").unwrap(),
        begin: "[",
        end: "]",
    };
    let mut text = "aba".to_owned();
    let mut buffer = String::new();
    surround.replace(&mut text, &mut buffer);
    assert_eq!(text, "a[b]a");
    assert_eq!(surround.regex().as_str(), "(b)");
    let mut empty = "zzz".to_owned();
    let mut buffer = String::new();
    surround.replace(&mut empty, &mut buffer);
    assert_eq!(empty, "zzz");
    let mut empty_replace = "zzz".to_owned();
    replace.replace(&mut empty_replace, &mut buffer);
    assert_eq!(empty_replace, "zzz");
}

#[test]
fn replacer_surround_advances_across_multiple_matches() {
    let surround = Replacer::RegexSurround {
        regex: Regex::new("(b)").unwrap(),
        begin: "[",
        end: "]",
    };
    let mut text = "b b".to_owned();
    let mut buffer = String::new();
    surround.replace(&mut text, &mut buffer);
    assert_eq!(text, "[b] [b]");
}
