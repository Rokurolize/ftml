/*
 * parsing/rule/impls/block/blocks/date.rs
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

use super::prelude::*;
use crate::parsing::rule::impls::block::parser::parse_wikidot_attributes;
use crate::tree::{DateItem, date_format_within_limits};
use regex::Regex;
use std::borrow::Cow;
use std::sync::LazyLock;
use time::format_description::well_known::{Iso8601, Rfc2822, Rfc3339};
use time::{Date, OffsetDateTime, PrimitiveDateTime, UtcOffset};

#[cfg(test)]
use crate::data::PageInfo;
#[cfg(test)]
use crate::layout::Layout;
#[cfg(test)]
use crate::render::Render;
#[cfg(test)]
use crate::settings::{WikitextMode, WikitextSettings};
#[cfg(test)]
use time::macros::{date, datetime};

pub const BLOCK_DATE: BlockRule = BlockRule {
    kind: BlockKind::Date,
    name: "block-date",
    accepts_names: &["date"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines_outside_body: false,
    parse_fn,
};

fn parse_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Parsing date block (name '{name}', in-head {in_head}, score {flag_score})");
    assert!(!flag_star, "Date doesn't allow star flag");
    assert!(!flag_score, "Date doesn't allow score flag");
    assert_block_name(&BLOCK_DATE, name);
    if parser.settings().layout.legacy() && name != "date" {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let (leading_ws_count, first_non_ws_pos, is_empty_head) =
        if parser.settings().layout.legacy() {
            let source = parser.full_text().inner();
            let (ws_count, non_ws_pos) =
                wikidot_date_leading_whitespace(source, opener_start, name);
            let empty_head = source
                .get(non_ws_pos..)
                .is_some_and(|rest| rest.starts_with("]]"));
            (ws_count, non_ws_pos, empty_head)
        } else {
            (0, 0, false)
        };

    let (value, mut arguments) =
        parser.get_head_name_map_wikidot_same_line_attrs(&BLOCK_DATE, in_head)?;
    let (value, authored_format, timezone_count, arg_timezone) =
        if parser.settings().layout.legacy() {
            if is_empty_head {
                return ok!(Elements::None);
            }
            if is_wikidot_numeric_timestamp(&value) {
                let timestamp = arguments
                    .take_explicit_empty_value("timestamp")
                    .or_else(|| arguments.get("timestamp"));
                let value = match timestamp {
                    Some(ts) if ts.is_empty() => return ok!(Elements::None),
                    Some(ts) => ts,
                    None => value,
                };
                let authored_format = arguments
                    .take_explicit_empty_value("format")
                    .or_else(|| arguments.get("format"));
                let timezone_count = arguments.count_key("tz");
                let arg_timezone = arguments.get("tz");
                (value, authored_format, timezone_count, arg_timezone)
            } else if leading_ws_count < 2 {
                return Err(parser.make_err(ParseErrorKind::BlockMalformedArguments));
            } else {
                let head_end = parser.current().span_start();
                let head_close_start = head_end.saturating_sub(2);
                let raw_body = parser
                    .full_text()
                    .inner()
                    .get(first_non_ws_pos..head_close_start)
                    .unwrap_or("");
                let stripped = strip_wikidot_comments(raw_body);
                if stripped.contains('\n') || stripped.contains('\r') {
                    return Err(parser.make_err(ParseErrorKind::BlockMalformedArguments));
                }
                let mut head_args = parse_wikidot_attributes(&stripped);
                let timestamp = head_args
                    .take_explicit_empty_value("timestamp")
                    .or_else(|| head_args.get("timestamp"));
                let Some(timestamp) = timestamp.filter(|ts| !ts.is_empty()) else {
                    return ok!(Elements::None);
                };
                let authored_format = head_args
                    .take_explicit_empty_value("format")
                    .or_else(|| head_args.get("format"))
                    .map(|fmt| Cow::Owned(fmt.into_owned()));
                let timezone_count = head_args.count_key("tz");
                let arg_timezone =
                    head_args.get("tz").map(|tz| Cow::Owned(tz.into_owned()));
                (
                    Cow::Owned(timestamp.into_owned()),
                    authored_format,
                    timezone_count,
                    arg_timezone,
                )
            }
        } else {
            // A format whose value evaluated to empty through raw inline markup keeps
            // live's escape placeholders; its class serializes as `format_%FF<n>%FF`.
            let authored_format = arguments
                .take_explicit_empty_value("format")
                .or_else(|| arguments.get("format"));
            let timezone_count = arguments.count_key("tz");
            let arg_timezone = arguments.get("tz");
            (value, authored_format, timezone_count, arg_timezone)
        };
    let (format, ago_hover) = split_ago_hover_format(authored_format.clone());
    // Live Wikidot keeps an authored |agohover suffix inside the format class
    // string verbatim and ignores a hover attribute, so the Wikidot layout
    // keeps the authored format whole. The native layout uses the flag.
    let (format, hover) = if parser.settings().layout.legacy() {
        (authored_format, false)
    } else {
        (
            filter_supported_format(format),
            arguments.get("hover").as_deref() == Some("true") || ago_hover,
        )
    };

    if parser.settings().layout.legacy() && !is_wikidot_numeric_timestamp(&value) {
        return Err(parser.make_err(ParseErrorKind::BlockMalformedArguments));
    }

    let mut date = parse_date(&value)
        .map_err(|_| parser.make_err(ParseErrorKind::BlockMalformedArguments))?;

    if let Some(arg) = arg_timezone {
        if parser.settings().layout.legacy() {
            if timezone_count == 1
                && let Ok(offset) = parse_wikidot_timezone(&arg)
                && let Some(with_timezone) = date.add_timezone(offset)
            {
                date = with_timezone;
            }
        } else {
            let offset = parse_timezone(&arg)
                .map_err(|_| parser.make_err(ParseErrorKind::BlockMalformedArguments))?;
            date = match date.add_timezone(offset) {
                Some(date) => date,
                None => {
                    return Err(conflicting_timezone_error(parser, arg.as_ref(), offset));
                }
            };
        }
    }

    ok!(Element::Date {
        value: Box::new(date),
        format: format.map(Box::new),
        hover
    })
}

fn wikidot_date_leading_whitespace(
    source: &str,
    opener_start: usize,
    name: &str,
) -> (usize, usize) {
    let mut pos = opener_start + 2 + name.len();
    let bytes = source.as_bytes();
    let mut ws_count = 0usize;
    while pos < bytes.len() {
        if source[pos..].starts_with("[!--") {
            if let Some(end) = source[pos + 4..].find("--]") {
                pos += 4 + end + 3;
                continue;
            }
            break;
        }
        if matches!(bytes[pos], b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C) {
            ws_count += 1;
            pos += 1;
            continue;
        }
        break;
    }
    (ws_count, pos)
}

fn is_wikidot_numeric_timestamp(value: &str) -> bool {
    let digits = value.strip_prefix('-').unwrap_or(value);
    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
}

pub(crate) fn strip_wikidot_comments(text: &str) -> Cow<'_, str> {
    if !text.contains("[!--") {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("[!--") {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + 4..];
        if let Some(end) = after_open.find("--]") {
            rest = &after_open[end + 3..];
        } else {
            out.push_str(&rest[start..]);
            return Cow::Owned(out);
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

fn filter_supported_format<'t>(format: Option<Cow<'t, str>>) -> Option<Cow<'t, str>> {
    match format {
        Some(format) if date_format_within_limits(&format) => Some(format),
        Some(format) => {
            let len = format.len();
            warn!("Ignoring over-limit date format ({len} bytes)");
            None
        }
        None => None,
    }
}

fn conflicting_timezone_error(
    parser: &Parser,
    argument: &str,
    parsed: UtcOffset,
) -> ParseError {
    warn!(
        "Date block has two specified timezones (argument {argument}, parsed {parsed})"
    );
    parser.make_err(ParseErrorKind::BlockMalformedArguments)
}

fn split_ago_hover_format<'t>(
    date_format: Option<Cow<'t, str>>,
) -> (Option<Cow<'t, str>>, bool) {
    match date_format {
        Some(Cow::Borrowed(date_format)) => match date_format.strip_suffix("|agohover") {
            Some(display_format) => (Some(Cow::Borrowed(display_format)), true),
            None => (Some(Cow::Borrowed(date_format)), false),
        },
        Some(Cow::Owned(date_format)) => match date_format.strip_suffix("|agohover") {
            Some(display_format) => (Some(Cow::Owned(display_format.to_owned())), true),
            None => (Some(Cow::Owned(date_format)), false),
        },
        None => (None, false),
    }
}

/// Clamp a decimal integer too long for i128 to the i64 bounds, the way
/// live Wikidot saturates its integer parse.
fn saturate_long_unix_timestamp(value: &str) -> Option<i64> {
    let digits = value.strip_prefix('-').unwrap_or(value);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(if value.starts_with('-') {
        i64::MIN
    } else {
        i64::MAX
    })
}

fn parse_date(value: &str) -> Result<DateItem, DateParseError> {
    debug!("Parsing possible date value '{value}'");

    if value.eq_ignore_ascii_case("now") || value == "." {
        trace!("Was now");
        return Ok(now().into());
    }

    if let Ok(timestamp) = value.parse::<i64>() {
        trace!("Was UNIX timestamp '{timestamp}'");
        match OffsetDateTime::from_unix_timestamp(timestamp) {
            Ok(date) => return Ok(date.into()),
            // Live Wikidot still renders timestamps outside the calendar
            // range with its algorithmic date, so the raw value is kept.
            Err(_) => return Ok(DateItem::Timestamp(timestamp)),
        }
    }

    // Live Wikidot clamps out-of-range integers to the i64 bounds.
    if let Ok(timestamp) = value.parse::<i128>() {
        trace!("Was out-of-range UNIX timestamp '{timestamp}'");
        return Ok(DateItem::Timestamp(
            timestamp.clamp(i64::MIN as i128, i64::MAX as i128) as i64,
        ));
    }

    if let Some(timestamp) = saturate_long_unix_timestamp(value) {
        trace!("Was over-long UNIX timestamp '{timestamp}'");
        return Ok(DateItem::Timestamp(timestamp));
    }

    if let Ok(datetime_tz) = OffsetDateTime::parse(value, &Rfc3339) {
        trace!("Was RFC 3339 datetime string, result '{datetime_tz}'");
        return Ok(datetime_tz.into());
    }

    if let Ok(datetime_tz) = OffsetDateTime::parse(value, &Iso8601::PARSING) {
        trace!("Was ISO 8601 datetime string, result '{datetime_tz}'");
        return Ok(datetime_tz.into());
    }

    if let Ok(datetime) = PrimitiveDateTime::parse(value, &Iso8601::PARSING) {
        trace!("Was ISO 8601 datetime string (no timezone), result '{datetime}'");
        return Ok(datetime.into());
    }

    if let Ok(datetime_tz) = OffsetDateTime::parse(value, &Rfc2822) {
        trace!("Was RFC 2822 datetime string, result '{datetime_tz}'");
        return Ok(datetime_tz.into());
    }

    if let Ok(date) = Date::parse(value, &Iso8601::PARSING) {
        trace!("Was ISO 8601 date string, result '{date}'");
        return Ok(date.into());
    }

    Err(DateParseError)
}

enum TimezoneNotation {
    HourMinute { sign: i32, hour: i32, minute: i32 },
    BareSeconds(i32),
}

impl TimezoneNotation {
    fn parse(value: &str) -> Result<Self, DateParseError> {
        static TIMEZONE_REGEX: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"^(\+|-)?([0-9]{1,2}):?([0-9]{2})?$").unwrap());

        if let Some(captures) = TIMEZONE_REGEX.captures(value) {
            let sign = if captures.get(1).is_some_and(|mtch| mtch.as_str() == "-") {
                -1
            } else {
                1
            };

            let hour = captures
                .get(2)
                .expect("No hour in timezone despite match")
                .as_str()
                .parse::<i32>()
                .expect("Hour wasn't integer despite match");

            let minute = match captures.get(3) {
                None => 0,
                Some(mtch) => mtch
                    .as_str()
                    .parse::<i32>()
                    .expect("Minute wasn't integer despite match"),
            };

            return Ok(TimezoneNotation::HourMinute { sign, hour, minute });
        }

        match value.parse::<i32>() {
            Ok(seconds) => Ok(TimezoneNotation::BareSeconds(seconds)),
            Err(_) => Err(DateParseError),
        }
    }

    fn offset_seconds(self) -> i32 {
        match self {
            TimezoneNotation::HourMinute { sign, hour, minute } => {
                sign * (hour * 3600 + minute * 60)
            }
            TimezoneNotation::BareSeconds(seconds) => seconds,
        }
    }
}

fn parse_timezone(value: &str) -> Result<UtcOffset, DateParseError> {
    debug!("Parsing possible timezone value '{value}'");

    let notation = TimezoneNotation::parse(value)?;
    match notation {
        TimezoneNotation::HourMinute { sign, hour, minute } => {
            trace!("Was offset via +HH:MM (sign {sign}, hour {hour}, minute {minute})");
        }
        TimezoneNotation::BareSeconds(seconds) => {
            trace!("Was offset in seconds ({seconds})");
        }
    }
    get_offset(notation.offset_seconds())
}

fn parse_wikidot_timezone(value: &str) -> Result<UtcOffset, DateParseError> {
    static TIMEZONE_REGEX: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^([+-])?([0-9]{1,2})(?::([0-9]{2}))?$").unwrap());
    let captures = TIMEZONE_REGEX.captures(value).ok_or(DateParseError)?;
    let negative = captures.get(1).is_some_and(|sign| sign.as_str() == "-");
    let hour = captures[2].parse::<i32>().map_err(|_| DateParseError)?;
    let minute = captures.get(3).map_or(0, |value| {
        value
            .as_str()
            .parse::<i32>()
            .expect("two captured digits fit in i32")
    });
    if hour > 23 || minute > 59 || negative && hour == 0 && minute == 0 {
        return Err(DateParseError);
    }
    let seconds = (hour * 3600 + minute * 60) * if negative { -1 } else { 1 };
    get_offset(seconds)
}

#[derive(Debug, PartialEq, Eq)]
struct DateParseError;

#[inline]
fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

#[inline]
fn get_offset(seconds: i32) -> Result<UtcOffset, DateParseError> {
    UtcOffset::from_whole_seconds(seconds).map_err(|_| DateParseError)
}

#[test]
fn date() {
    fn dates_equal(date1: DateItem, date2: DateItem) -> bool {
        let timestamp1 = date1.timestamp();
        let timestamp2 = date2.timestamp();

        (timestamp1 - timestamp2).abs() < 5
    }

    macro_rules! test_ok {
        ($input:expr, $date:expr $(,)?) => {{
            let actual = parse_date($input).expect("Datetime parse didn't succeed");
            let expected = $date.into();

            if !dates_equal(actual, expected) {
                panic!(
                    "Actual date value doesn't match expected\nactual: {:?}\nexpected: {:?}",
                    actual,
                    expected,
                );
            }
        }};
    }

    macro_rules! test_err {
        ($input:expr $(,)?) => {{
            parse_date($input).expect_err("Error case for datetime parse succeeded");
        }};
    }

    macro_rules! timestamp {
        ($timestamp:expr $(,)?) => {
            OffsetDateTime::from_unix_timestamp($timestamp)
                .expect("Unable to parse datetime from timestamp")
        };
    }

    test_ok!(".", now());
    test_ok!("now", now());
    test_ok!("Now", now());
    test_ok!("NOW", now());
    test_ok!("1600000000", timestamp!(1600000000));
    test_ok!("-1000", timestamp!(-1000));
    test_ok!("0", timestamp!(0));
    test_ok!("2001-09-11", date!(2001 - 09 - 11));
    test_ok!(
        "2007-05-12T09:34:51.026490",
        datetime!(2007-05-12 09:34:51.026490),
    );
    test_ok!(
        "2007-05-12T09:34:51.026490+04:00",
        datetime!(2007-05-12 09:34:51.026490+04:00),
    );
    test_ok!(
        "2007-05-12T09:34:51.026490-04:00",
        datetime!(2007-05-12 09:34:51.026490-04:00),
    );
    test_err!("");
    test_err!("*");
    test_err!("foobar");
    test_err!("2001-09");
    test_err!("2001/09");
    test_err!("2001/09-11");
    test_err!("2001-09/11");
}

#[test]
fn timezone() {
    macro_rules! test_ok {
        ($input:expr, $offset:expr) => {{
            let actual = parse_timezone(&$input).expect("Timezone parse didn't succeed");

            assert_eq!(
                actual,
                UtcOffset::from_whole_seconds($offset).expect("Invalid timezone offset"),
                "Actual timezone value doesn't match expected",
            );
        }};
    }

    macro_rules! test_err {
        ($input:expr) => {{
            parse_timezone($input).expect_err("Error case for timezone parse succeeded");
        }};
    }

    test_ok!("12345", 12345);
    test_ok!("+12345", 12345);
    test_ok!("-12345", -12345);

    test_ok!("8:00", 8 * 60 * 60);
    test_ok!("+8:00", 8 * 60 * 60);
    test_ok!("-8:00", -8 * 60 * 60);

    test_ok!("08:00", 8 * 60 * 60);
    test_ok!("+08:00", 8 * 60 * 60);
    test_ok!("-08:00", -8 * 60 * 60);

    test_ok!("08:00", 8 * 60 * 60);
    test_ok!("+08:00", 8 * 60 * 60);
    test_ok!("-08:00", -8 * 60 * 60);

    test_ok!("0800", 8 * 60 * 60);
    test_ok!("+0800", 8 * 60 * 60);
    test_ok!("-0800", -8 * 60 * 60);

    test_ok!("800", 8 * 60 * 60);
    test_ok!("+800", 8 * 60 * 60);
    test_ok!("-800", -8 * 60 * 60);

    test_err!("");
    test_err!("*");
    test_err!("8:0");
}

#[test]
fn split_ago_hover_format_removes_suffix_from_display_format() {
    assert_eq!(
        split_ago_hover_format(Some(Cow::Borrowed("%d. %m. %Y|agohover"))),
        (Some(Cow::Owned(String::from("%d. %m. %Y"))), true)
    );
}

#[test]
fn split_ago_hover_format_leaves_normal_format_unchanged() {
    assert_eq!(
        split_ago_hover_format(Some(Cow::Borrowed("%d. %m. %Y"))),
        (Some(Cow::Borrowed("%d. %m. %Y")), false)
    );
}

#[test]
fn parse_date_supports_non_rfc3339_datetime_formats() {
    assert_eq!(
        parse_date("20070512T093451+0400").expect("ISO 8601 datetime with basic offset"),
        DateItem::from(datetime!(2007-05-12 09:34:51+04:00)),
    );

    assert_eq!(
        parse_date("Tue, 1 Jul 2003 10:52:37 +0200").expect("RFC 2822 datetime"),
        DateItem::from(datetime!(2003-07-01 10:52:37+02:00)),
    );
}

#[test]
fn date_block_builds_element_with_format_and_ago_hover() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let tokenization = crate::tokenize(r#"[[date 2001-09-11 format="%Y|agohover"]]"#);
    let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(tree.elements.len(), 1);
    let paragraph = crate::test::element_container(&tree.elements[0]).expect("paragraph");
    assert_eq!(paragraph.elements().len(), 1);
    assert!(matches!(
        &paragraph.elements()[0],
        Element::Date { value, format, hover }
            if *value == Box::new(DateItem::from(date!(2001 - 09 - 11)))
                && format.as_ref().map(|value| value.as_ref().as_ref()) == Some("%Y")
                && *hover
    ));
}

#[cfg(feature = "html")]
#[test]
fn wikidot_date_block_accepts_only_unix_timestamps() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    let tokenization = crate::tokenize("[[date 1234567890]]");
    let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
    assert!(errors.is_empty(), "{errors:?}");
    assert!(matches!(
        tree.elements.as_slice(),
        [Element::Container(paragraph)]
            if matches!(paragraph.elements(), [Element::Date { .. }])
    ));

    let tokenization = crate::tokenize("[[date 2009-12-25]]");
    let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
    assert!(!errors.is_empty());
    let html = crate::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;
    assert_eq!(html, "<p>[[date 2009-12-25]]</p>");
}

#[test]
fn date_block_rejects_conflicting_parsed_and_argument_timezones() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization =
        crate::tokenize(r#"[[date 2007-05-12T09:34:51+04:00 tz="+08:00"]]"#);
    let (_tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

    assert!(
        errors
            .iter()
            .any(|error| error.kind() == ParseErrorKind::BlockMalformedArguments),
        "{errors:?}",
    );
}

#[cfg(feature = "html")]
#[test]
fn wikidot_date_head_distinguishes_single_vs_double_leading_whitespace() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |input: &str| {
        let tokenization = crate::tokenize(input);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body
    };

    for (input, expected) in [
        (
            "[[date timestamp=\"1700000000\"]]",
            "<p>[[date timestamp=&quot;1700000000&quot;]]</p>",
        ),
        (
            "[[date  timestamp=\"1700000000\"]]",
            "<p><span class=\"odate time_1700000000\">14 Nov 2023 22:13</span></p>",
        ),
        (
            "[[date  format=\"%Y\" timestamp=\"1700000000\"]]",
            "<p><span class=\"odate time_1700000000 format_%25Y\">14 Nov 2023 22:13</span></p>",
        ),
        ("[[date  foo]]", ""),
        ("[[date foo]]", "<p>[[date foo]]</p>"),
        ("[[date  foo bar]]", ""),
        ("[[date  +100]]", ""),
        ("[[date +100]]", "<p>[[date +100]]</p>"),
        ("[[date  format=\"%Y\"]]", ""),
        (
            "[[date format=\"%Y\"]]",
            "<p>[[date format=&quot;%Y&quot;]]</p>",
        ),
        ("[[date ]]", ""),
        ("[[date  ]]", ""),
        ("[[date  foo\nbar]]", "<p>[[date foo<br />\nbar]]</p>"),
        (
            "[[date [!--x--] timestamp=\"0\"]]",
            "<p><span class=\"odate time_0\">01 Jan 1970 00:00</span></p>",
        ),
        (
            "[[date [!--x--]timestamp=\"0\"]]",
            "<p>[[date timestamp=&quot;0&quot;]]</p>",
        ),
        ("[[date [!--x--] foo]]", ""),
        ("[[date [!--x--]foo]]", "<p>[[date foo]]</p>"),
    ] {
        assert_eq!(render(input), expected, "{input:?}");
    }
}

#[cfg(feature = "html")]
#[test]
fn date_block_rejects_newlines_in_or_between_attributes() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    for literal in [
        "[[date 1700000000 format=\"a\nb\"]]",
        "[[date 1700000000 hover=\"x\"\nformat=\"%Y\"]]",
    ] {
        let tokenization = crate::tokenize(literal);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body;
        assert!(html.contains("[[date 1700000000"), "{literal:?}: {html}");
    }

    let tokenization = crate::tokenize("[[date 1700000000\nformat=\"%Y\"]]");
    let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
    assert!(errors.is_empty(), "{errors:?}");
    let html = crate::render::html::HtmlRender
        .render(&tree, &page_info, &settings)
        .body;
    assert_eq!(
        html,
        "<p><span class=\"odate time_1700000000 format_%25Y\">14 Nov 2023 22:13</span></p>",
    );
}

#[cfg(feature = "html")]
#[test]
fn date_block_handles_vertical_tab_and_form_feed_separators() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |input: &str| {
        let tokenization = crate::tokenize(input);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        crate::render::html::HtmlRender
            .render(&tree, &page_info, &settings)
            .body
    };

    for (input, expected) in [
        (
            "[[date 1700000000\x0bformat=\"%Y\"]]",
            "<p><span class=\"odate time_1700000000 format_%25Y\">14 Nov 2023 22:13</span></p>",
        ),
        (
            "[[date 1700000000\x0b format=\"%Y\"]]",
            "<p><span class=\"odate time_1700000000 format_%25Y\">14 Nov 2023 22:13</span></p>",
        ),
        (
            "[[date 1700000000\x0b]]",
            "<p><span class=\"odate time_1700000000\">14 Nov 2023 22:13</span></p>",
        ),
        (
            "[[date 1700000000\x0cformat=\"%Y\"]]",
            "<p><span class=\"odate time_1700000000\">14 Nov 2023 22:13</span></p>",
        ),
        (
            "[[date 1700000000\x0c format=\"%Y\"]]",
            "<p><span class=\"odate time_1700000000\">14 Nov 2023 22:13</span></p>",
        ),
        (
            "[[date 1700000000\x0cfoo=\"bar\" format=\"%Y\"]]",
            "<p><span class=\"odate time_1700000000\">14 Nov 2023 22:13</span></p>",
        ),
        (
            "[[date 1700000000\x0c]]",
            "<p><span class=\"odate time_1700000000\">14 Nov 2023 22:13</span></p>",
        ),
        (
            "[[date 1700000000 \x0cformat=\"%Y\"]]",
            "<p><span class=\"odate time_1700000000 format_%25Y\">14 Nov 2023 22:13</span></p>",
        ),
        (
            "[[date 1700000000\x0b\x0cformat=\"%Y\"]]",
            "<p><span class=\"odate time_1700000000 format_%25Y\">14 Nov 2023 22:13</span></p>",
        ),
        (
            "[[date -100\x0bformat=\"%Y\"]]",
            "<p><span class=\"odate time_-100 format_%25Y\">31 Dec 1969 23:58</span></p>",
        ),
        (
            "[[date -100\x0cformat=\"%Y\"]]",
            "<p><span class=\"odate time_-100\">31 Dec 1969 23:58</span></p>",
        ),
        (
            "[[date  \x0b1700000000\x0bformat=\"%Y\"]]",
            "<p><span class=\"odate time_1700000000 format_%25Y\">14 Nov 2023 22:13</span></p>",
        ),
        (
            "[[date 1700000000\x0bformat=\"%Y\"",
            "<p>[[date 1700000000format=&quot;%Y&quot;</p>",
        ),
    ] {
        assert_eq!(render(input), expected, "{input:?}");
    }
}

#[cfg(test)]
mod targeted_date_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn date_helper_and_legacy_timezone_edges() {
        assert_eq!(strip_wikidot_comments("a[!--x--]b"), "ab");
        assert_eq!(strip_wikidot_comments("a[!--x"), "a[!--x");
        assert_eq!(strip_wikidot_comments("plain"), "plain");
        assert!(parse_wikidot_timezone("+09:30").is_ok());
        assert!(parse_wikidot_timezone("---").is_err());
        assert!(parse_wikidot_timezone("+99").is_err());
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        for source in [
            "[[date abc]]",
            "[[date  abc]]",
            "[[date  timestamp=\"abc\"]]",
            "[[date 1700000000 tz=\"+09:00\"]]",
            "[[date 9223372036854775808 tz=\"+09:00\"]]",
            "[[date  1700000000 tz=\"+09:00\"]]",
            "[[date \"[!--c--] 1700000000\"]]",
            "[[date [!--x--]]]",
        ] {
            let tokenization = crate::tokenize(source);
            let _ = crate::parse(&tokenization, &page_info, &settings);
        }
        let tokenization = crate::tokenize("[[date  timestamp=\"abc\"]]");
        let (_tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(
            errors
                .iter()
                .any(|error| { error.kind() == ParseErrorKind::BlockMalformedArguments })
        );
    }
}
