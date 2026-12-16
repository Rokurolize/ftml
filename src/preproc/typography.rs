/*
 * preproc/typography.rs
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

//! Perform Wikidot's typographical modifications.
//! For full information, see the original source file:
//! <https://github.com/gabrys/wikidot/blob/master/lib/Text_Wiki/Text/Wiki/Parse/Default/Typography.php>
//!
//! The transformations performed here are listed:
//! * `` .. '' to fancy double quotes
//! * ` .. ' to fancy single quotes
//! * ,, .. '' to fancy lowered double quotes
//! * ... to an ellipsis
//!
//! Em dash conversion was originally implemented here, however
//! it was moved to the parser to prevent typography from converting
//! the `--` in `[!--` and `--]` into em dashes.

use super::Replacer;
use regex::Regex;
use std::ops::Range;
use std::sync::LazyLock;

// ‘ - LEFT SINGLE QUOTATION MARK
// ’ - RIGHT SINGLE QUOTATION MARK
static SINGLE_QUOTES: LazyLock<Replacer> = LazyLock::new(|| Replacer::RegexSurround {
    regex: Regex::new(r"`(.*?)'").unwrap(),
    begin: "\u{2018}",
    end: "\u{2019}",
});

// “ - LEFT DOUBLE QUOTATION MARK
// ” - RIGHT DOUBLE QUOTATION MARK
static DOUBLE_QUOTES: LazyLock<Replacer> = LazyLock::new(|| Replacer::RegexSurround {
    regex: Regex::new(r"``(.*?)''").unwrap(),
    begin: "\u{201c}",
    end: "\u{201d}",
});

// „ - DOUBLE LOW-9 QUOTATION MARK
static LOW_DOUBLE_QUOTES: LazyLock<Replacer> =
    LazyLock::new(|| Replacer::RegexSurround {
        regex: Regex::new(r",,(.*?)''").unwrap(),
        begin: "\u{201e}",
        end: "\u{201d}",
    });

// … - HORIZONTAL ELLIPSIS
static HORIZONTAL_ELLIPSIS: LazyLock<Replacer> =
    LazyLock::new(|| Replacer::RegexReplace {
        regex: Regex::new(r"(?:^|[^\.])(?<repl>(\.\.|\. \. )\.)(?:[^\.]|$)").unwrap(),
        replacement: "\u{2026}",
    });

static URL_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"https?://[^\s<>\[\]"']+"#).unwrap());

const SENTINEL_START: char = '\u{F0000}';
const SENTINEL_END: char = '\u{F0001}';

fn collect_raw_span_ranges(text: &str, out: &mut Vec<Range<usize>>) {
    let bytes = text.as_bytes();
    let mut i = 0;

    while i + 1 < bytes.len() {
        if bytes[i] == b'@' && bytes[i + 1] == b'@' {
            if let Some(rel) = text[i + 2..].find("@@") {
                let end = i + 2 + rel + 2;
                out.push(i..end);
                i = end;
                continue;
            }
        } else if bytes[i] == b'@' && bytes[i + 1] == b'<' {
            if let Some(rel) = text[i + 2..].find(">@") {
                let end = i + 2 + rel + 2;
                out.push(i..end);
                i = end;
                continue;
            }
        }
        i += 1;
    }
}

fn collect_url_ranges(text: &str, out: &mut Vec<Range<usize>>) {
    for mat in URL_REGEX.find_iter(text) {
        out.push(mat.start()..mat.end());
    }
}

fn collect_block_attr_ranges(text: &str, out: &mut Vec<Range<usize>>) {
    let bytes = text.as_bytes();
    let mut i = 0;

    while i + 3 < bytes.len() {
        if bytes[i] == b'[' && bytes[i + 1] == b'[' {
            // Skip closing tags like [[/div]]
            if bytes[i + 2] == b'/' {
                i += 3;
                continue;
            }

            // Scan to matching `]]` on the same line
            let rest = &text[i + 2..];
            let line_end = rest.find('\n').unwrap_or(rest.len());
            let line = &rest[..line_end];

            if let Some(close_rel) = line.find("]]") {
                let inner = &line[..close_rel];
                if inner.contains('=') {
                    if let Some(ws_rel) = inner.find(|c: char| c.is_ascii_whitespace()) {
                        let attr_start = i + 2 + ws_rel;
                        let attr_end = i + 2 + close_rel + 2;
                        out.push(attr_start..attr_end);
                    }
                }
                i += 2 + close_rel + 2;
                continue;
            }
        }
        i += 1;
    }
}

fn collect_protected_ranges(text: &str) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    collect_raw_span_ranges(text, &mut ranges);
    collect_url_ranges(text, &mut ranges);
    collect_block_attr_ranges(text, &mut ranges);

    if ranges.is_empty() {
        return ranges;
    }

    ranges.sort_unstable_by_key(|r| (r.start, r.end));
    let mut merged: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        if let Some(last) = merged.last_mut() {
            if range.start <= last.end {
                last.end = last.end.max(range.end);
                continue;
            }
        }
        merged.push(range);
    }
    merged
}

fn apply_replacers(text: &mut String, buffer: &mut String) {
    macro_rules! replace {
        ($replacer:expr) => {
            $replacer.replace(text, buffer)
        };
    }

    // Quotes
    replace!(DOUBLE_QUOTES);
    replace!(LOW_DOUBLE_QUOTES);
    replace!(SINGLE_QUOTES);

    // Miscellaneous
    replace!(HORIZONTAL_ELLIPSIS);
}

/// Performs all typographic substitutions in-place in the given text
pub fn substitute(text: &mut String) {
    let mut buffer = String::new();
    debug!("Performing typography substitutions");

    let protected = collect_protected_ranges(text);
    if protected.is_empty() {
        apply_replacers(text, &mut buffer);
        return;
    }

    // Replace protected spans with collision-free sentinels so outer quote pairs
    // skip delimiters inside protected spans while inner text stays untouched.
    if !text.contains(SENTINEL_START) && !text.contains(SENTINEL_END) {
        let mut saved = Vec::with_capacity(protected.len());
        let mut masked = String::with_capacity(text.len());
        let mut cursor = 0;

        for (idx, range) in protected.into_iter().enumerate() {
            masked.push_str(&text[cursor..range.start]);
            saved.push(text[range.start..range.end].to_owned());
            masked.push(SENTINEL_START);
            masked.push_str(&idx.to_string());
            masked.push(SENTINEL_END);
            cursor = range.end;
        }
        masked.push_str(&text[cursor..]);

        apply_replacers(&mut masked, &mut buffer);

        text.clear();
        let mut rest = masked.as_str();
        while let Some(start) = rest.find(SENTINEL_START) {
            text.push_str(&rest[..start]);
            let after_start = &rest[start + SENTINEL_START.len_utf8()..];
            let Some(end) = after_start.find(SENTINEL_END) else {
                text.push(SENTINEL_START);
                rest = after_start;
                break;
            };
            let idx_str = &after_start[..end];
            if let Ok(idx) = idx_str.parse::<usize>() {
                if let Some(original) = saved.get(idx) {
                    text.push_str(original);
                }
            }
            rest = &after_start[end + SENTINEL_END.len_utf8()..];
        }
        text.push_str(rest);
    } else {
        // Fallback if input already contains our private-use sentinel characters.
        let mut rebuilt = String::with_capacity(text.len());
        let mut cursor = 0;
        for range in protected {
            let mut segment = text[cursor..range.start].to_owned();
            apply_replacers(&mut segment, &mut buffer);
            rebuilt.push_str(&segment);
            rebuilt.push_str(&text[range.start..range.end]);
            cursor = range.end;
        }
        let mut tail = text[cursor..].to_owned();
        apply_replacers(&mut tail, &mut buffer);
        rebuilt.push_str(&tail);
        *text = rebuilt;
    }
}

#[cfg(test)]
const TEST_CASES: [(&str, &str); 21] = [
    (
        "John laughed. ``You'll never defeat me!''\n``That's where you're wrong...''",
        "John laughed. “You'll never defeat me!”\n“That's where you're wrong…”",
    ),
    (
        ",,あんたは馬鹿です！''\n``Ehh?''\n,,本当！''\n[[footnoteblock]]",
        "„あんたは馬鹿です！”\n“Ehh?”\n„本当！”\n[[footnoteblock]]",
    ),
    (
        "**ENTITY MAKES DRAMATIC MOTION** . . . ",
        "**ENTITY MAKES DRAMATIC MOTION** … ",
    ),
    ("Whales... they are cool", "Whales… they are cool"),
    ("Whales ... they are cool", "Whales … they are cool"),
    ("Whales. . . they are cool", "Whales… they are cool"),
    ("Whales . . . they are cool", "Whales … they are cool"),
    ("...why would you think that?", "…why would you think that?"),
    (
        "... why would you think that?",
        "… why would you think that?",
    ),
    (
        ". . .why would you think that?",
        "…why would you think that?",
    ),
    (
        ". . . why would you think that?",
        "… why would you think that?",
    ),
    ("how could you...", "how could you…"),
    ("how could you ...", "how could you …"),
    ("how could you. . .", "how could you…"),
    ("how could you . . .", "how could you …"),
    // Spaced with extra dot after 3rd
    (". . .. ....", ". . .. ...."),
    // Multiple spaced dots in a row
    ("... . . . . . .", "… … …"),
    // Too many dots
    (".... ..", ".... .."),
    ("..........", ".........."),
    // Groups of three dots
    ("... ... ...", "… … …"),
    // Groups of three, mixed spaced and continuous
    ("... . . . ...", "… … …"),
];

#[test]
fn regexes() {
    let _ = &*SINGLE_QUOTES;
    let _ = &*DOUBLE_QUOTES;
    let _ = &*LOW_DOUBLE_QUOTES;
    let _ = &*HORIZONTAL_ELLIPSIS;
    let _ = &*URL_REGEX;
}

#[test]
fn test_substitute() {
    use super::test::test_substitution;

    test_substitution("typography", substitute, &TEST_CASES);
}

#[test]
fn test_substitute_protects_raw_spans_urls_and_block_attrs() {
    use super::test::test_substitution;

    const PROTECTED_CASES: [(&str, &str); 6] = [
        (
            "@@``literal'' and a...b@@ outside ``quoted...''",
            "@@``literal'' and a...b@@ outside “quoted…”",
        ),
        (
            "@<``raw'' and x...y>@ outside `single'",
            "@<``raw'' and x...y>@ outside ‘single’",
        ),
        (
            "See https://example.com/a...b?q=``x'' and wait...",
            "See https://example.com/a...b?q=``x'' and wait…",
        ),
        ("``outer @@inner''@@ end''", "“outer @@inner''@@ end”"),
        (
            r#"[[div style="background: url(\"https://example.com/a...b\")" title="``keep''"]]hello...[[/div]]"#,
            r#"[[div style="background: url(\"https://example.com/a...b\")" title="``keep''"]]hello…[[/div]]"#,
        ),
        (
            "[[span title=\"a...b\"]]``text''[[/span]]",
            "[[span title=\"a...b\"]]“text”[[/span]]",
        ),
    ];

    test_substitution("typography-protected", substitute, &PROTECTED_CASES);
}
