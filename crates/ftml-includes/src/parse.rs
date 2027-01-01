/*
 * includes/parse.rs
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

mod parser {
    // Since pest generates some code that clippy doesn't like
    #![allow(clippy::empty_docs)]

    #[derive(Parser, Debug)]
    #[grammar = "grammar.pest"]
    pub struct IncludeParser;
}

use self::parser::*;
use super::IncludeRef;
use ftml_core::VariableMap;
use ftml_core::data::{PageRef, PageRefParseError};
use ftml_core::layout::Layout;
use ftml_core::settings::WikitextSettings;
use pest::Parser;
use pest::iterators::{Pair, Pairs};
use std::borrow::Cow;

/// The character set PHP's default `trim()` strips, which is what live applies
/// to each include argument value (at both ends).
const INCLUDE_ARGUMENT_TRIM: [char; 6] = [' ', '\t', '\n', '\r', '\0', '\u{000b}'];

#[derive(Debug)]
struct RawIncludeArgument<'t> {
    key: &'t str,
    value: &'t str,
    authored_empty_value: bool,
}

/// Parses a single include block in the text.
///
/// # Arguments
/// The "start" argument is the index at which the include block starts.
/// It does not necessarily relate to the index of the include within the text str.
///
/// # Return values
/// Returns a tuple of an [`IncludeRef`] that represents the included text and a usize that
/// represents the end index of the include block, such that start..end covers the full include
/// block (before the include goes through).
#[cfg(test)]
pub fn parse_include_block<'t>(
    text: &'t str,
    start: usize,
) -> Result<(IncludeRef<'t>, usize), IncludeParseError> {
    parse_include_block_inner(text, start, false).map(|(include, end, _)| (include, end))
}

pub(crate) fn parse_include_block_with_settings<'t>(
    text: &'t str,
    start: usize,
    settings: &WikitextSettings,
) -> Result<(IncludeRef<'t>, usize, &'t str), IncludeParseError> {
    let allow_revision =
        settings.layout == Layout::Wikijump && !settings.mode.is_nav_content();
    parse_include_block_inner(text, start, allow_revision)
}

fn parse_include_block_inner<'t>(
    text: &'t str,
    start: usize,
    allow_revision: bool,
) -> Result<(IncludeRef<'t>, usize, &'t str), IncludeParseError> {
    ftml_core::work::observe_input(text.len());
    match IncludeParser::parse(Rule::include, &text[start..]) {
        Ok(mut pairs) => {
            let first = pairs.next().expect("No pairs returned on successful parse");
            let span = first.as_span();

            debug!("Parsed include block");

            let mut pairs = first.into_inner();
            let target = pairs.next().ok_or(IncludeParseError)?;
            let include = process_pairs(&target, pairs, allow_revision)?;

            Ok((include, start + span.end(), target.as_str()))
        }
        Err(error) => {
            warn!("Include block was invalid: {error}");
            Err(IncludeParseError)
        }
    }
}

fn process_pairs<'t>(
    target: &Pair<'t, Rule>,
    mut pairs: Pairs<'t, Rule>,
    allow_revision: bool,
) -> Result<IncludeRef<'t>, IncludeParseError> {
    let page_raw = target.as_str();
    let (base_target, revision, section) = if target.as_rule() == Rule::empty_target {
        ("", None, None)
    } else if allow_revision
        && let Some((base, number)) = split_include_revision(page_raw)
    {
        (base, Some(number), None)
    } else if let Some((base, section)) = split_include_section(page_raw) {
        (base, None, Some(section))
    } else {
        (page_raw, None, None)
    };
    let page_ref = if target.as_rule() == Rule::empty_target {
        PageRef::page_only("")
    } else {
        PageRef::parse_include(base_target)?
    };

    trace!("Got page for include {page_ref:?}");
    let mut raw_arguments = Vec::new();
    let argument_tail = pairs
        .next()
        .map(|pair| {
            debug_assert_eq!(pair.as_rule(), Rule::argument_tail);
            pair.as_str()
        })
        .unwrap_or_default();
    scan_include_arguments(argument_tail, &mut raw_arguments);

    let spaced_empty_separator = argument_tail.strip_prefix('|').is_some_and(|spacing| {
        !spacing.is_empty() && spacing.bytes().all(|byte| matches!(byte, b' ' | b'\t'))
    });
    let mut arguments = Vec::new();
    let mut variables = VariableMap::new();
    for raw in &raw_arguments {
        ftml_core::work::record_work(1);
        if raw.authored_empty_value {
            continue;
        }
        arguments.push((Cow::Borrowed(raw.key), Cow::Borrowed(raw.value)));
        variables
            .entry(Cow::Borrowed(raw.key))
            .or_insert_with(|| Cow::Borrowed(raw.value));
    }

    Ok(IncludeRef::with_arguments(page_ref, variables, arguments)
        .with_spaced_empty_separator(spaced_empty_separator)
        .with_revision(revision)
        .with_section(section))
}

fn split_include_revision(target: &str) -> Option<(&str, u32)> {
    const SUFFIX: &str = "@rev=";
    let (base, number) = target.split_once(SUFFIX)?;
    if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let value = number.parse::<i32>().ok()?;
    let page = PageRef::parse_include(base).ok()?;
    if page.page().is_empty() {
        return None;
    }
    Some((base, value as u32))
}

fn split_include_section(target: &str) -> Option<(&str, Cow<'_, str>)> {
    let with_brace = target.strip_suffix('}')?;
    let (base, raw) = with_brace.rsplit_once('{')?;
    if base.is_empty() {
        return None;
    }
    PageRef::parse_include(base).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
        trimmed.parse::<usize>().ok()?;
        return Some((base, Cow::Borrowed(trimmed)));
    }
    if trimmed
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        let selector = if trimmed.bytes().any(|byte| byte.is_ascii_uppercase()) {
            Cow::Owned(trimmed.to_ascii_lowercase())
        } else {
            Cow::Borrowed(trimmed)
        };
        return Some((base, selector));
    }
    None
}

fn scan_include_arguments<'t>(
    tail: &'t str,
    arguments: &mut Vec<RawIncludeArgument<'t>>,
) {
    for segment in tail.split('|') {
        ftml_core::work::record_work(1);
        scan_include_argument_segment(segment, arguments);
    }
}

fn scan_include_argument_segment<'t>(
    segment: &'t str,
    arguments: &mut Vec<RawIncludeArgument<'t>>,
) {
    let source = trim_include_space_start(segment);
    let key_end = include_argument_key_end(source);
    if key_end == 0 {
        return;
    }

    let key = &source[..key_end];
    let after_key = trim_include_space_start(&source[key_end..]);
    let Some(after_equals) = after_key.strip_prefix('=') else {
        return;
    };
    let value = trim_include_space_start(after_equals);
    // Live trims each argument value with PHP's default trim set at both ends.
    // Comments are not stripped here: live keeps them inside the value and only
    // drops them when the substituted page text is rendered.
    let value = value.trim_end_matches(INCLUDE_ARGUMENT_TRIM);
    let authored_empty_value = value.is_empty();

    trace!("Adding argument for include (key '{key}', value '{value}')");
    arguments.push(RawIncludeArgument {
        key,
        value,
        authored_empty_value,
    });
}

fn include_argument_key_end(source: &str) -> usize {
    let bytes = source.as_bytes();
    let mut index = 0;

    while index < bytes.len() {
        ftml_core::work::record_work(1);
        if bytes[index].is_ascii_alphanumeric() || matches!(bytes[index], b'-' | b'_') {
            index += 1;
            continue;
        }
        if bytes[index..].starts_with(b"{$") {
            let reference_start = index;
            index += 2;
            let name_start = index;
            while index < bytes.len()
                && (bytes[index].is_ascii_alphanumeric()
                    || matches!(bytes[index], b'-' | b'_'))
            {
                ftml_core::work::record_work(1);
                index += 1;
            }
            if index == name_start || bytes.get(index) != Some(&b'}') {
                return reference_start;
            }
            index += 1;
            continue;
        }
        break;
    }

    index
}

/// Leading PHP `trim()` of one include argument segment or field.
///
/// This deliberately does not skip comments: live keeps a comment as part of
/// the argument text, so whitespace after a comment is interior whitespace.
fn trim_include_space_start(source: &str) -> &str {
    let bytes = source.as_bytes();
    let mut index = 0;

    while matches!(
        bytes.get(index),
        Some(b' ' | b'\n' | b'\t' | b'\r' | b'\0' | b'\x0b')
    ) {
        ftml_core::work::record_work(1);
        index += 1;
    }

    &source[index..]
}

#[derive(Debug, PartialEq, Eq)]
pub struct IncludeParseError;

impl From<PageRefParseError> for IncludeParseError {
    #[inline]
    fn from(_: PageRefParseError) -> Self {
        std::convert::identity(IncludeParseError)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;

    #[test]
    fn include_parse_error_converts_from_page_ref_parse_error() {
        let error = IncludeParseError::from(PageRefParseError);
        assert_eq!(error, IncludeParseError);
    }

    #[test]
    fn page_reference_rejects_unicode_blanks_that_live_keeps_literal() {
        for blank in ['\u{85}', '\u{a0}'] {
            for input in [
                format!("[[include :site:page{blank}]]"),
                format!("[[include :site{blank}:page]]"),
            ] {
                assert!(parse_include_block(&input, 0).is_err(), "{input:?}");
            }
        }
    }

    #[test]
    fn refcorr376_empty_target_spacing() {
        for spacing in ["  ", "\t"] {
            let input = format!("[[include{spacing}]]");
            let (include, end) = parse_include_block(&input, 0).unwrap();
            assert_eq!(include.page_ref().page(), "");
            assert_eq!(end, input.len());
        }
        for tail in ["", " ", "\n", " |k=x", "  |k=x"] {
            assert!(parse_include_block(&format!("[[include{tail}]]"), 0).is_err());
        }
    }

    #[test]
    fn parse_include_block_rejects_empty_page_reference() {
        let error = parse_include_block("[[include :scp-wiki:/]]", 0)
            .expect_err("empty include page should reject");

        assert_eq!(error, IncludeParseError);
    }

    #[test]
    fn parse_include_block_accepts_an_empty_normalized_page_name() {
        let (include, _) = parse_include_block("[[include :::]]", 0)
            .expect("a colon run should parse as an empty page name");

        assert_eq!(include.page_ref().site(), None);
        assert_eq!(include.page_ref().page(), "");
    }

    #[test]
    fn parse_include_block_accepts_a_pair_page_that_normalizes_to_empty() {
        let (include, _) = parse_include_block("[[include :sandbox-for-codex:---]]", 0)
            .expect("a pair whose page normalizes to empty should parse");

        assert_eq!(include.page_ref().site(), Some("sandbox-for-codex"));
        assert_eq!(include.page_ref().page(), "");
    }

    #[test]
    fn parse_include_block_canonicalizes_dotted_host_site() {
        let (include, _) =
            parse_include_block("[[include :scp-jp.wikidot.com:component:jstyles]]", 0)
                .expect("dotted include should parse");
        assert_eq!(
            include.page_ref(),
            &PageRef::page_and_site("scp-jp", "component:jstyles"),
        );

        let (include, _) =
            parse_include_block("[[include :scp-jp-wikidot-com:component:jstyles]]", 0)
                .expect("dashed include should parse");
        assert_eq!(
            include.page_ref(),
            &PageRef::page_and_site("scp-jp-wikidot-com", "component:jstyles"),
        );
    }

    #[test]
    fn parse_include_block_splits_arguments_at_pipes_inside_comments() {
        let source = concat!(
            "[[include :scp-wiki:component:mapping-source\n",
            "facility=-- |\n",
            "x=66 |\n",
            "[!--textclass=subtitlemap|\n",
            "text=G-GOC|--]\n",
            "]]\n",
        );

        let (include, end) =
            parse_include_block(source, 0).expect("include should parse");

        assert_eq!(end, source.len() - 1);
        assert_eq!(
            include.page_ref(),
            &PageRef::page_and_site("scp-wiki", "component:mapping-source")
        );
        assert_eq!(
            include.variables().get("facility").map(Cow::as_ref),
            Some("--")
        );
        assert_eq!(include.variables().get("x").map(Cow::as_ref), Some("66"));
        assert!(!include.variables().contains_key("textclass"));
        assert_eq!(
            include.variables().get("text").map(Cow::as_ref),
            Some("G-GOC")
        );
    }

    #[test]
    fn parse_include_block_cuts_argument_values_at_pipes_inside_comments() {
        let (include, _) =
            parse_include_block("[[include page | marker=[!-- a|b --]HELLO]]", 0)
                .expect("include should parse");

        assert_eq!(
            include.variables().get("marker").map(Cow::as_ref),
            Some("[!-- a"),
        );
        assert!(!include.variables().contains_key("b"));
    }

    #[test]
    fn parse_include_block_accepts_unterminated_comments_in_arguments() {
        let (include, _) =
            parse_include_block("[[include page | marker=[!-- unclosed]]", 0)
                .expect("include should parse");

        assert_eq!(
            include.variables().get("marker").map(Cow::as_ref),
            Some("[!-- unclosed"),
        );
    }

    #[test]
    fn parse_include_block_records_only_the_live_spaced_empty_separator_shape() {
        for source in ["[[include page | ]]", "[[include PAGE |\t]]"] {
            let (include, end) =
                parse_include_block(source, 0).expect("include should parse");
            assert_eq!(end, source.len(), "{source:?}");
            assert!(include.has_spaced_empty_separator(), "{source:?}");
            assert!(include.variables().is_empty(), "{source:?}");
        }

        for source in [
            "[[include page]]",
            "[[include page |]]",
            "[[include page ||]]",
            "[[include page || ]]",
            "[[include page | a=1]]",
            "[[include page a=1 | ]]",
        ] {
            let (include, _) =
                parse_include_block(source, 0).expect("include should parse");
            assert!(!include.has_spaced_empty_separator(), "{source:?}");
        }
    }

    #[test]
    fn parse_include_block_enforces_the_live_target_boundary() {
        for source in [
            "[[include page |x=1]]",
            "[[include page\t|x=1]]",
            "[[include page\n|x=1\n]]",
            "[[include page x=1]]",
            "[[include page]]",
        ] {
            parse_include_block(source, 0)
                .expect("spaced or target-only include should parse");
        }

        for source in [
            "[[include page|x=1]]",
            "[[include \"page\" |x=1]]",
            "[[include 'page' |x=1]]",
        ] {
            assert!(
                parse_include_block(source, 0).is_err(),
                "tight separators and quoted targets must remain literal: {source:?}",
            );
        }

        let (include, _) =
            parse_include_block("[[include :run-owned:component |x=1]]", 0)
                .expect("a leading-colon target with a site and page should parse");
        assert_eq!(
            include.page_ref(),
            &PageRef::page_and_site("run-owned", "component"),
        );
    }

    #[test]
    fn inert_segments_resume_without_changing_duplicate_state() {
        let source = concat!(
            "[[include page ",
            "|FLAG|x=|日本語=discarded|x=2|x=3|n=\"A|quoted-suffix\"",
            "|[!-- ignored=1|also-ignored=2 --]|z=4|trailing-key]]",
        );
        let (include, end) =
            parse_include_block(source, 0).expect("include should recover");

        assert_eq!(end, source.len());
        assert_eq!(include.variables().get("x").map(Cow::as_ref), Some("2"));
        assert_eq!(include.variables().get("n").map(Cow::as_ref), Some("\"A"),);
        assert_eq!(include.variables().get("z").map(Cow::as_ref), Some("4"));
        assert_eq!(
            include.variables().get("also-ignored").map(Cow::as_ref),
            Some("2 --]"),
        );
        for inert in ["FLAG", "日本語", "quoted-suffix", "ignored"] {
            assert!(!include.variables().contains_key(inert), "{inert}");
        }
    }

    #[test]
    fn include_argument_segment_scans_are_bounded() {
        const RUNS: usize = 4_096;

        let mut source = String::from("[[include page ");
        for index in 0..RUNS {
            source.push_str(&format!(
                "|FLAG{index}|empty{index}=|日本語{index}=discarded|quoted{index}=\"A|B\"|[!--ignored{index}=1|still-ignored=2--]"
            ));
        }
        source.push_str("|x=winner]]");

        ftml_core::work::reset_work();
        let (include, end) =
            parse_include_block(&source, 0).expect("long include should parse");
        assert_eq!(end, source.len());
        assert_eq!(
            include.variables().get("x").map(Cow::as_ref),
            Some("winner"),
        );
        assert!(
            ftml_core::work::work_within_linear_bound(256, 4096),
            "work {} exceeded linear bound for {} input bytes",
            ftml_core::work::work_units(),
            ftml_core::work::input_bytes(),
        );

        let mut unterminated = String::from("[[include page ");
        for _ in 0..RUNS {
            unterminated.push_str("|FLAG|x=|日本語=1|\"A|B\"|[!--");
        }
        unterminated.push_str("]]");
        ftml_core::work::reset_work();
        let (_, end) = parse_include_block(&unterminated, 0)
            .expect("unterminated comments should not reject an include");
        assert_eq!(end, unterminated.len());
        assert!(
            ftml_core::work::work_within_linear_bound(256, 4096),
            "work {} exceeded linear bound for {} input bytes",
            ftml_core::work::work_units(),
            ftml_core::work::input_bytes(),
        );
    }

    #[test]
    fn recursive_include_arguments_are_stored_without_expansion() {
        let mut source = String::from("[[include page |a={$a}{$a}|a=x");
        for index in 0..24 {
            source.push_str(&format!("|dummy{index}=x"));
        }
        source.push_str("]]");

        let (include, _) = parse_include_block(&source, 0).expect("include should parse");
        let total_size = include
            .arguments()
            .iter()
            .map(|(key, value)| key.len() + value.len())
            .sum::<usize>();

        assert_eq!(
            include.variables().get("a").map(Cow::as_ref),
            Some("{$a}{$a}"),
        );
        assert!(
            total_size <= source.len(),
            "stored arguments exceeded the source size: {total_size} bytes",
        );
    }

    #[test]
    fn mutually_recursive_include_arguments_are_stored_without_expansion() {
        let source = format!(
            "[[include page |a={{$b}}{{$b}}|b={{$a}}{{$a}}|a=x|{}]]",
            (0..24)
                .map(|index| format!("dummy{index}=x"))
                .collect::<Vec<_>>()
                .join("|"),
        );
        let (include, _) = parse_include_block(&source, 0).expect("include should parse");
        let total_size = include
            .arguments()
            .iter()
            .map(|(key, value)| key.len() + value.len())
            .sum::<usize>();

        assert_eq!(
            include.variables().get("a").map(Cow::as_ref),
            Some("{$b}{$b}"),
        );
        assert_eq!(
            include.variables().get("b").map(Cow::as_ref),
            Some("{$a}{$a}"),
        );
        assert!(
            total_size <= source.len(),
            "stored arguments exceeded the source size: {total_size} bytes",
        );
    }

    #[test]
    fn include_argument_values_use_the_live_php_trim_set() {
        for whitespace in [' ', '\t', '\n', '\r', '\0', '\u{000b}'] {
            for source in [
                format!("[[include page | a={whitespace}x{whitespace}]]"),
                format!("[[include page | a={whitespace}x{whitespace}| b=2]]"),
            ] {
                let (include, _) =
                    parse_include_block(&source, 0).expect("include should parse");
                assert_eq!(
                    include.variables().get("a").map(Cow::as_ref),
                    Some("x"),
                    "{source:?}",
                );
            }
        }

        for source in [
            "[[include page | a=\u{00a0}x\u{00a0}]]",
            "[[include page | a=\u{000c}x\u{000c}]]",
            "[[include page | a=\u{2003}x\u{2003}]]",
        ] {
            let (include, _) =
                parse_include_block(source, 0).expect("include should parse");
            let value = include.variables().get("a").map(Cow::as_ref);
            let expected = &source["[[include page | a=".len()..source.len() - 2];
            assert_eq!(value, Some(expected), "{source:?}");
        }
    }

    #[test]
    fn include_argument_trim_does_not_cross_comments() {
        let (include, _) = parse_include_block("[[include page | a= [!--c--] x ]]", 0)
            .expect("include should parse");
        assert_eq!(
            include.variables().get("a").map(Cow::as_ref),
            Some("[!--c--] x"),
        );

        for source in [
            "[[include page | [!--c--]a=1]]",
            "[[include page | [!--c--] a=1]]",
            "[[include page | a [!--c--]=1]]",
        ] {
            let (include, _) =
                parse_include_block(source, 0).expect("include should parse");
            assert!(
                !include.variables().contains_key("a"),
                "{source:?}: {:?}",
                include.variables(),
            );
        }
    }

    #[test]
    fn include_arguments_keep_their_raw_unexpanded_values() {
        let (include, _) =
            parse_include_block("[[include page | a=x | b={$a}{$a} | c=prefix-{$b}]]", 0)
                .expect("include should parse");

        assert_eq!(include.variables().get("a").map(Cow::as_ref), Some("x"));
        assert_eq!(
            include.variables().get("b").map(Cow::as_ref),
            Some("{$a}{$a}"),
        );
        assert_eq!(
            include.variables().get("c").map(Cow::as_ref),
            Some("prefix-{$b}"),
        );
        assert_eq!(
            include.arguments().as_slice(),
            [
                (Cow::Borrowed("a"), Cow::Borrowed("x")),
                (Cow::Borrowed("b"), Cow::Borrowed("{$a}{$a}")),
                (Cow::Borrowed("c"), Cow::Borrowed("prefix-{$b}")),
            ]
            .as_slice(),
        );
    }
    #[test]
    fn include_argument_key_stops_at_incomplete_variable_references() {
        assert_eq!(include_argument_key_end("{$"), 0);
        assert_eq!(include_argument_key_end("a{$"), 1);
        assert_eq!(include_argument_key_end("a{$name}"), 8);
        assert_eq!(include_argument_key_end("{$name"), 0);
    }

    #[test]
    fn wikijump_revision_suffixes_parse_into_typed_revision() {
        let wikijump = WikitextSettings::from_mode(
            ftml_core::settings::WikitextMode::Page,
            Layout::Wikijump,
        );
        let wikidot = WikitextSettings::from_mode(
            ftml_core::settings::WikitextMode::Page,
            Layout::Wikidot,
        );
        let source = concat!(
            "[[include :site.wikidot.com:cat:box@rev=10 |rev=abc|revision=123]]\n",
            "[[include box |rev=10|revision=@rev=11]]\n",
            "[[include box@rev=0]]\n",
            "[[include box{2}]]\n",
        );
        let lines: Vec<&str> = source.lines().collect();
        let first = parse_include_block_with_settings(lines[0], 0, &wikijump)
            .expect("pinned include should parse");
        assert_eq!(
            first.0.page_ref(),
            &PageRef::page_and_site("site", "cat:box")
        );
        assert_eq!(first.0.revision(), Some(10));
        assert_eq!(first.0.section(), None);
        assert_eq!(first.0.variables().get("rev").map(Cow::as_ref), Some("abc"));
        assert_eq!(
            first.0.variables().get("revision").map(Cow::as_ref),
            Some("123")
        );
        let second = parse_include_block_with_settings(lines[1], 0, &wikijump)
            .expect("argument-only include should parse");
        assert_eq!(second.0.revision(), None);
        assert_eq!(second.0.variables().get("rev").map(Cow::as_ref), Some("10"));
        assert_eq!(
            second.0.variables().get("revision").map(Cow::as_ref),
            Some("@rev=11")
        );
        let third = parse_include_block_with_settings(lines[2], 0, &wikijump)
            .expect("zero revision should parse");
        assert_eq!(third.0.page_ref(), &PageRef::page_only("box"));
        assert_eq!(third.0.revision(), Some(0));
        let fourth = parse_include_block_with_settings(lines[3], 0, &wikijump)
            .expect("section include should parse");
        assert_eq!(fourth.0.section(), Some("2"));
        assert_eq!(
            parse_include_block_with_settings(lines[0], 0, &wikidot).unwrap_err(),
            IncludeParseError
        );
        assert_eq!(
            parse_include_block_with_settings(lines[3], 0, &wikidot)
                .expect("section include should parse in wikidot layout")
                .0
                .section(),
            Some("2")
        );
        let nav = WikitextSettings::from_mode(
            ftml_core::settings::WikitextMode::PageNav,
            Layout::Wikijump,
        );
        assert_eq!(
            parse_include_block_with_settings("[[include box@rev=0]]", 0, &nav)
                .unwrap_err(),
            IncludeParseError
        );
    }

    #[test]
    fn revision_selectors_reject_malformed_suffixes() {
        let wikijump = WikitextSettings::from_mode(
            ftml_core::settings::WikitextMode::Page,
            Layout::Wikijump,
        );
        for source in [
            "[[include x@rev=]]",
            "[[include x@rev=-1]]",
            "[[include x@rev=+1]]",
            "[[include x@rev=2147483648]]",
            "[[include x@rev=1.0]]",
            "[[include x@rev=1@rev=2]]",
            "[[include @rev=1]]",
            "[[include ---@rev=1]]",
        ] {
            assert_eq!(
                parse_include_block_with_settings(source, 0, &wikijump).unwrap_err(),
                IncludeParseError,
                "{source}"
            );
        }
    }

    #[test]
    fn section_selectors_are_validated_and_normalized() {
        let wikidot = WikitextSettings::from_mode(
            ftml_core::settings::WikitextMode::Page,
            Layout::Wikidot,
        );
        for (source, expected) in [
            ("[[include box{2}]]", "2"),
            ("[[include :site:cat:box{License}]]", "license"),
            ("[[include box{intro-1_a}]]", "intro-1_a"),
        ] {
            let (include, _, _) = parse_include_block_with_settings(source, 0, &wikidot)
                .expect("valid section selector should parse");
            assert_eq!(include.section(), Some(expected), "{source}");
        }
        for source in [
            "[[include box{}]]",
            "[[include box{   }]]",
            "[[include box{ 2 }]]",
            "[[include box{999999999999999999999999999999}]]",
            "[[include box{a b}]]",
            "[[include box{a.b}]]",
            "[[include a!b{1}]]",
            "[[include {2}]]",
            "[[include :site:box{1}]]",
        ] {
            let result = parse_include_block_with_settings(source, 0, &wikidot);
            if source == "[[include :site:box{1}]]" {
                let (include, _, _) =
                    result.expect("site pair with section should parse");
                assert_eq!(include.page_ref(), &PageRef::page_and_site("site", "box"));
                assert_eq!(include.section(), Some("1"));
            } else {
                assert_eq!(result.unwrap_err(), IncludeParseError, "{source}");
            }
        }
    }
}
