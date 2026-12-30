/*
 * render/html/escape.rs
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

use super::buffer;
use crate::preproc::typography::{
    WIKIDOT_LEFT_GUILLEMET_SENTINEL, WIKIDOT_LITERAL_BDQUO_SENTINEL,
    WIKIDOT_LITERAL_ELLIPSIS_SENTINEL, WIKIDOT_LITERAL_EM_DASH_SENTINEL,
    WIKIDOT_LITERAL_LDQUO_SENTINEL, WIKIDOT_LITERAL_LSQUO_SENTINEL,
    WIKIDOT_LITERAL_RDQUO_SENTINEL, WIKIDOT_LITERAL_RSQUO_SENTINEL,
    WIKIDOT_RIGHT_GUILLEMET_SENTINEL, WIKIDOT_STRIPPED_FFFD_SENTINEL,
    WIKIDOT_TYPOGRAPHY_NBSP_SENTINEL, restore_wikidot_literal_typography_sentinels,
};

fn ascii_without_escape_bytes(s: &str, specials: &[u8]) -> bool {
    !s.as_bytes().iter().any(|byte| specials.contains(byte)) && s.is_ascii()
}

pub fn escape_wikidot_raw(buffer: &mut String, s: &str) {
    if ascii_without_escape_bytes(s, b" ><&'\"\0") {
        buffer::push_str(buffer, s);
        return;
    }
    let buffer_start = buffer.len();
    let mut start = 0;

    for (index, byte) in s.bytes().enumerate() {
        let escaped = match byte {
            b' ' => "&#32;",
            b'>' => "&gt;",
            b'<' => "&lt;",
            b'&' => "&amp;",
            b'\'' => "'",
            b'"' => "&quot;",
            b'\0' => " ",
            _ => continue,
        };

        if start < index {
            buffer::push_str(buffer, &s[start..index]);
        }

        buffer::push_str(buffer, escaped);
        start = index + 1;
    }

    if start < s.len() {
        buffer::push_str(buffer, &s[start..]);
    }
    if !s.is_ascii()
        && let restored =
            restore_wikidot_literal_typography_sentinels(&buffer[buffer_start..])
        && (matches!(restored, std::borrow::Cow::Owned(_))
            || restored.contains([
                '\u{a0}',
                WIKIDOT_TYPOGRAPHY_NBSP_SENTINEL,
                WIKIDOT_STRIPPED_FFFD_SENTINEL,
            ]))
    {
        let escaped = restored
            .replace('\u{a0}', "&nbsp;")
            .replace(WIKIDOT_TYPOGRAPHY_NBSP_SENTINEL, "&#160;")
            .replace(WIKIDOT_STRIPPED_FFFD_SENTINEL, "");
        buffer.truncate(buffer_start);
        buffer::push_str(buffer, &escaped);
    }
}

pub fn escape_wikidot_math(buffer: &mut String, s: &str) {
    if ascii_without_escape_bytes(s, b"<>&\"\0") {
        buffer::push_str(buffer, s);
        return;
    }
    let buffer_start = buffer.len();
    let mut start = 0;

    for (index, byte) in s.bytes().enumerate() {
        let escaped = match byte {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            b'\0' => " ",
            _ => continue,
        };

        if start < index {
            buffer::push_str(buffer, &s[start..index]);
        }

        buffer::push_str(buffer, escaped);
        start = index + 1;
    }

    if start < s.len() {
        buffer::push_str(buffer, &s[start..]);
    }
    if !s.is_ascii()
        && let restored =
            restore_wikidot_literal_typography_sentinels(&buffer[buffer_start..])
        && (matches!(restored, std::borrow::Cow::Owned(_))
            || restored.contains([
                '\u{a0}',
                WIKIDOT_TYPOGRAPHY_NBSP_SENTINEL,
                WIKIDOT_STRIPPED_FFFD_SENTINEL,
            ]))
    {
        let escaped = restored
            .replace('\u{a0}', "&nbsp;")
            .replace(WIKIDOT_TYPOGRAPHY_NBSP_SENTINEL, "&#160;")
            .replace(WIKIDOT_STRIPPED_FFFD_SENTINEL, "");
        buffer.truncate(buffer_start);
        buffer::push_str(buffer, &escaped);
    }
}

pub fn escape_wikidot_angle_raw(buffer: &mut String, s: &str) {
    escape_wikidot_raw(buffer, s);
}

fn escape_with_apostrophe_mode(
    buffer: &mut String,
    s: &str,
    apostrophe: &'static str,
    preserve_nul: bool,
) {
    let specials: &[u8] = if preserve_nul { b"><&'\"" } else { b"><&'\"\0" };
    if ascii_without_escape_bytes(s, specials) {
        buffer::push_str(buffer, s);
        return;
    }
    let buffer_start = buffer.len();
    let mut start = 0;

    for (index, byte) in s.bytes().enumerate() {
        let escaped = match byte {
            b'>' => "&gt;",
            b'<' => "&lt;",
            b'&' => "&amp;",
            b'\'' => apostrophe,
            b'"' => "&quot;",
            b'\0' if !preserve_nul => " ",
            _ => continue,
        };

        if start < index {
            buffer::push_str(buffer, &s[start..index]);
        }

        buffer::push_str(buffer, escaped);
        start = index + 1;
    }

    if start < s.len() {
        buffer::push_str(buffer, &s[start..]);
    }
    if !s.is_ascii()
        && let std::borrow::Cow::Owned(restored) =
            restore_wikidot_literal_typography_sentinels(&buffer[buffer_start..])
    {
        buffer.truncate(buffer_start);
        buffer::push_str(buffer, &restored);
    }
}

fn escape_with_apostrophe(buffer: &mut String, s: &str, apostrophe: &'static str) {
    escape_with_apostrophe_mode(buffer, s, apostrophe, false);
}

pub fn escape(buffer: &mut String, s: &str) {
    escape_with_apostrophe(buffer, s, "&#39;");
}

pub fn escape_preserving_nul(buffer: &mut String, s: &str) {
    escape_with_apostrophe_mode(buffer, s, "&#39;", true);
}

pub fn escape_wikidot_text_content(buffer: &mut String, s: &str) {
    escape_wikidot_text_content_mode(buffer, s, false);
}

pub fn escape_wikidot_text_content_preserving_nul(buffer: &mut String, s: &str) {
    escape_wikidot_text_content_mode(buffer, s, true);
}

fn escape_wikidot_text_ascii(
    buffer: &mut String,
    s: &str,
    preserve_nul: bool,
    apostrophe: bool,
) {
    let mut start = 0;

    for (index, byte) in s.bytes().enumerate() {
        let escaped = match byte {
            b'>' => "&gt;",
            b'<' => "&lt;",
            b'&' => "&amp;",
            b'\'' if apostrophe => "&#39;",
            b'"' => "&quot;",
            b'\0' if !preserve_nul => " ",
            _ => continue,
        };

        if start < index {
            buffer::push_str(buffer, &s[start..index]);
        }

        buffer::push_str(buffer, escaped);
        start = index + 1;
    }

    if start < s.len() {
        buffer::push_str(buffer, &s[start..]);
    }
}

fn escape_wikidot_text_content_mode(buffer: &mut String, s: &str, preserve_nul: bool) {
    if s.is_ascii() {
        escape_wikidot_text_ascii(buffer, s, preserve_nul, false);
        return;
    }
    let mut start = 0;

    for (index, ch) in s.char_indices() {
        let escaped = match ch {
            '>' => "&gt;",
            '<' => "&lt;",
            '&' => "&amp;",
            '"' => "&quot;",
            '\0' if !preserve_nul => " ",
            WIKIDOT_LEFT_GUILLEMET_SENTINEL => "&#171;",
            WIKIDOT_RIGHT_GUILLEMET_SENTINEL => "&#187;",
            WIKIDOT_LITERAL_EM_DASH_SENTINEL => "\u{2014}",
            WIKIDOT_LITERAL_LSQUO_SENTINEL => "\u{2018}",
            WIKIDOT_LITERAL_RSQUO_SENTINEL => "\u{2019}",
            WIKIDOT_LITERAL_LDQUO_SENTINEL => "\u{201c}",
            WIKIDOT_LITERAL_RDQUO_SENTINEL => "\u{201d}",
            WIKIDOT_LITERAL_BDQUO_SENTINEL => "\u{201e}",
            WIKIDOT_LITERAL_ELLIPSIS_SENTINEL => "\u{2026}",
            WIKIDOT_TYPOGRAPHY_NBSP_SENTINEL => "&#160;",
            WIKIDOT_STRIPPED_FFFD_SENTINEL => "",
            '\u{a0}' => "&nbsp;",
            '\u{2014}' => "&#8212;",
            '\u{2018}' => "&#8216;",
            '\u{2019}' => "&#8217;",
            '\u{201c}' => "&#8220;",
            '\u{201d}' => "&#8221;",
            '\u{201e}' => "&#8222;",
            '\u{2026}' => "&#8230;",
            _ => continue,
        };

        if start < index {
            buffer::push_str(buffer, &s[start..index]);
        }

        buffer::push_str(buffer, escaped);
        start = index + ch.len_utf8();
    }

    if start < s.len() {
        buffer::push_str(buffer, &s[start..]);
    }
}

pub fn escape_wikidot_attribute(buffer: &mut String, s: &str) {
    let buffer_start = buffer.len();
    escape_with_apostrophe(buffer, s, "'");
    if !s.is_ascii()
        && buffer[buffer_start..].contains([
            WIKIDOT_TYPOGRAPHY_NBSP_SENTINEL,
            WIKIDOT_STRIPPED_FFFD_SENTINEL,
        ])
    {
        let escaped = buffer[buffer_start..]
            .replace(WIKIDOT_TYPOGRAPHY_NBSP_SENTINEL, "&#160;")
            .replace(WIKIDOT_STRIPPED_FFFD_SENTINEL, "");
        buffer.truncate(buffer_start);
        buffer::push_str(buffer, &escaped);
    }
}

pub fn escape_wikidot_iframe_attribute(buffer: &mut String, s: &str) {
    let buffer_start = buffer.len();
    escape_with_apostrophe(buffer, s, "'");
    if !s.is_ascii() && buffer[buffer_start..].contains('\u{a0}') {
        let escaped = buffer[buffer_start..].replace('\u{a0}', "&nbsp;");
        buffer.truncate(buffer_start);
        buffer::push_str(buffer, &escaped);
    }
}

pub fn escape_wikidot_attribute_preserving_nul(buffer: &mut String, s: &str) {
    escape_with_apostrophe_mode(buffer, s, "'", true);
}

pub fn escape_wikidot_text(buffer: &mut String, s: &str) {
    escape_wikidot_text_mode(buffer, s, false);
}

pub fn escape_wikidot_text_preserving_nul(buffer: &mut String, s: &str) {
    escape_wikidot_text_mode(buffer, s, true);
}

fn escape_wikidot_text_mode(buffer: &mut String, s: &str, preserve_nul: bool) {
    if s.is_ascii() {
        escape_wikidot_text_ascii(buffer, s, preserve_nul, true);
        return;
    }
    let mut start = 0;

    for (index, ch) in s.char_indices() {
        let escaped = match ch {
            '>' => "&gt;",
            '<' => "&lt;",
            '&' => "&amp;",
            '\'' => "&#39;",
            '"' => "&quot;",
            '\0' if !preserve_nul => " ",
            WIKIDOT_LEFT_GUILLEMET_SENTINEL => "&#171;",
            WIKIDOT_RIGHT_GUILLEMET_SENTINEL => "&#187;",
            WIKIDOT_LITERAL_EM_DASH_SENTINEL => "\u{2014}",
            WIKIDOT_LITERAL_LSQUO_SENTINEL => "\u{2018}",
            WIKIDOT_LITERAL_RSQUO_SENTINEL => "\u{2019}",
            WIKIDOT_LITERAL_LDQUO_SENTINEL => "\u{201c}",
            WIKIDOT_LITERAL_RDQUO_SENTINEL => "\u{201d}",
            WIKIDOT_LITERAL_BDQUO_SENTINEL => "\u{201e}",
            WIKIDOT_LITERAL_ELLIPSIS_SENTINEL => "\u{2026}",
            WIKIDOT_TYPOGRAPHY_NBSP_SENTINEL => "&#160;",
            WIKIDOT_STRIPPED_FFFD_SENTINEL => "",
            '\u{a0}' => "&nbsp;",
            '\u{2014}' => "&#8212;",
            '\u{2018}' => "&#8216;",
            '\u{2019}' => "&#8217;",
            '\u{201c}' => "&#8220;",
            '\u{201d}' => "&#8221;",
            '\u{201e}' => "&#8222;",
            '\u{2026}' => "&#8230;",
            _ => continue,
        };

        if start < index {
            buffer::push_str(buffer, &s[start..index]);
        }

        buffer::push_str(buffer, escaped);
        start = index + ch.len_utf8();
    }

    if start < s.len() {
        buffer::push_str(buffer, &s[start..]);
    }
}

#[test]
fn test() {
    macro_rules! test {
        ($input:expr, $expected:expr $(,)?) => {{
            let mut buffer = String::new();
            escape(&mut buffer, $input);

            assert_eq!(&buffer, $expected, "Escaped HTML doesn't match expected");
        }};
    }

    test!("", "");
    test!("Hello, world!", "Hello, world!");
    test!("x + 3 > 19, solve for x", "x + 3 &gt; 19, solve for x");
    test!(
        "<script>alert('test');</script>",
        "&lt;script&gt;alert(&#39;test&#39;);&lt;/script&gt;",
    );
    test!(
        "S & C Plastic's location",
        "S &amp; C Plastic&#39;s location",
    );
    test!("null\0byte", "null byte");
    test!("日本語 < α & β", "日本語 &lt; α &amp; β");
    macro_rules! test_raw {
        ($input:expr, $expected:expr $(,)?) => {{
            let mut buffer = String::new();
            escape_wikidot_raw(&mut buffer, $input);

            assert_eq!(&buffer, $expected, "Escaped HTML doesn't match expected");
        }};
    }

    test_raw!("a 0 2px", "a&#32;0&#32;2px");
    test_raw!(" a ", "&#32;a&#32;");
    test_raw!("a&b <c>", "a&amp;b&#32;&lt;c&gt;");

    macro_rules! test_wikidot_text {
        ($input:expr, $expected:expr $(,)?) => {{
            let mut buffer = String::new();
            escape_wikidot_text(&mut buffer, $input);

            assert_eq!(&buffer, $expected);
        }};
    }

    test_wikidot_text!("", "");
    test_wikidot_text!("a", "a");
    test_wikidot_text!("\u{a0}", "&nbsp;");
    test_wikidot_text!("\u{fdd3}", "&#160;");
    test_wikidot_text!("\u{2014}", "&#8212;");
    test_wikidot_text!("\u{fdd2}", "\u{2014}");
    test_wikidot_text!(
        "\u{fdd6}\u{fdd7}\u{fdd8}\u{fdd9}\u{fdda}\u{fddb}",
        "\u{2018}\u{2019}\u{201c}\u{201d}\u{201e}\u{2026}"
    );
    test!("a\u{fdd2}\u{fddb}b", "a\u{2014}\u{2026}b");
    test_wikidot_text!("\u{2018}", "&#8216;");
    test_wikidot_text!("\u{2019}", "&#8217;");
    test_wikidot_text!("\u{201c}", "&#8220;");
    test_wikidot_text!("\u{201d}", "&#8221;");
    test_wikidot_text!("\u{201e}", "&#8222;");
    test_wikidot_text!("\u{2026}", "&#8230;");
}

#[cfg(test)]
mod targeted_tests {
    use super::*;

    #[test]
    fn escaping_helpers_cover_nul_and_sentinel_paths() {
        let mut buffer = String::new();
        escape_preserving_nul(&mut buffer, "a\0b&");
        assert_eq!(buffer, "a\0b&amp;");
        let mut buffer = String::new();
        escape_wikidot_attribute_preserving_nul(&mut buffer, "a\0b'");
        assert_eq!(buffer, "a\0b'");
        let mut buffer = String::new();
        escape_wikidot_iframe_attribute(&mut buffer, "a\u{a0}b'");
        assert!(buffer.contains("&nbsp;"));
        let mut buffer = String::new();
        escape_wikidot_attribute(
            &mut buffer,
            &format!(
                "a{WIKIDOT_TYPOGRAPHY_NBSP_SENTINEL}\0{WIKIDOT_STRIPPED_FFFD_SENTINEL}"
            ),
        );
        assert!(buffer.contains("&#160;"));
        let mut buffer = String::new();
        escape_wikidot_math(&mut buffer, "a\0<>&\"");
        assert!(buffer.contains(" "));
        let mut buffer = String::new();
        escape_wikidot_text_preserving_nul(&mut buffer, "a\0\u{a0}\u{2014}");
        assert!(buffer.contains('\0'));
        let mut buffer = String::new();
        escape_wikidot_text_content_preserving_nul(&mut buffer, "a\0\u{fdd3}");
        assert!(buffer.contains('\0'));
        let mut buffer = String::new();
        escape_wikidot_text(&mut buffer, &format!("a{WIKIDOT_STRIPPED_FFFD_SENTINEL}b"));
        assert_eq!(buffer, "ab");
    }
}
