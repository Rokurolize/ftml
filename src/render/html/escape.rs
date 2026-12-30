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

use crate::preproc::typography::{
    WIKIDOT_LEFT_GUILLEMET_SENTINEL, WIKIDOT_RIGHT_GUILLEMET_SENTINEL,
    WIKIDOT_STRIPPED_FFFD_SENTINEL, WIKIDOT_TYPOGRAPHY_NBSP_SENTINEL,
    wikidot_literal_typography_from_sentinel,
};

/// How one escaper treats the characters beyond the shared `&<>"` core.
///
/// Every public escaper in this module is the same single pass with a
/// different mode: byte escapes for the ASCII specials, and a character
/// map for the non-ASCII Wikidot sentinels and typography characters.
/// Mapping happens as the pass visits each character, so output is
/// written straight into the destination buffer. The previous shape ran
/// the byte pass first and then repaired the result with a sentinel
/// restore plus up to three whole-string `replace` post-passes, each
/// allocating a fresh string and copying the output again.
#[derive(Debug, Clone, Copy)]
struct EscapeMode {
    /// Replacement for a plain space (raw blocks only).
    space: Option<&'static str>,
    /// Replacement for `'`; `None` writes it literally.
    apostrophe: Option<&'static str>,
    /// Replacement for NUL; `None` preserves NUL bytes as-is.
    nul: Option<&'static str>,
    /// Replacement for a literal no-break space character.
    nbsp_char: Option<&'static str>,
    /// Replacement for the typography NBSP sentinel.
    nbsp_sentinel: Option<&'static str>,
    /// Replacement for the stripped-FFFD sentinel.
    stripped_fffd: Option<&'static str>,
    /// Text modes only: guillemet sentinels become `&#171;` / `&#187;`,
    /// and literal typography characters become numeric entities.
    text_entities: bool,
}

#[derive(Debug, Clone, Copy)]
enum EscapedChar {
    Str(&'static str),
    Char(char),
}

impl EscapeMode {
    fn byte_escape(self, byte: u8) -> Option<&'static str> {
        match byte {
            b' ' => self.space,
            b'>' => Some("&gt;"),
            b'<' => Some("&lt;"),
            b'&' => Some("&amp;"),
            b'\'' => self.apostrophe,
            b'"' => Some("&quot;"),
            b'\0' => self.nul,
            _ => None,
        }
    }

    fn char_escape(self, ch: char) -> Option<EscapedChar> {
        // Literal-typography sentinels restore to the literal character
        // in every mode; the modes differ only in the replacements below.
        if let Some(literal) = wikidot_literal_typography_from_sentinel(ch) {
            return Some(EscapedChar::Char(literal));
        }

        match ch {
            '\u{a0}' => self.nbsp_char.map(EscapedChar::Str),
            WIKIDOT_TYPOGRAPHY_NBSP_SENTINEL => self.nbsp_sentinel.map(EscapedChar::Str),
            WIKIDOT_STRIPPED_FFFD_SENTINEL => self.stripped_fffd.map(EscapedChar::Str),
            WIKIDOT_LEFT_GUILLEMET_SENTINEL if self.text_entities => {
                Some(EscapedChar::Str("&#171;"))
            }
            WIKIDOT_RIGHT_GUILLEMET_SENTINEL if self.text_entities => {
                Some(EscapedChar::Str("&#187;"))
            }
            '\u{2014}' if self.text_entities => Some(EscapedChar::Str("&#8212;")),
            '\u{2018}' if self.text_entities => Some(EscapedChar::Str("&#8216;")),
            '\u{2019}' if self.text_entities => Some(EscapedChar::Str("&#8217;")),
            '\u{201c}' if self.text_entities => Some(EscapedChar::Str("&#8220;")),
            '\u{201d}' if self.text_entities => Some(EscapedChar::Str("&#8221;")),
            '\u{201e}' if self.text_entities => Some(EscapedChar::Str("&#8222;")),
            '\u{2026}' if self.text_entities => Some(EscapedChar::Str("&#8230;")),
            _ => None,
        }
    }
}

fn escape_mode(buffer: &mut String, s: &str, mode: EscapeMode) {
    if s.is_ascii() && !s.bytes().any(|byte| mode.byte_escape(byte).is_some()) {
        buffer.push_str(s);
        return;
    }

    let bytes = s.as_bytes();
    let mut start = 0;
    let mut index = 0;

    while index < bytes.len() {
        if bytes[index].is_ascii() {
            let Some(escaped) = mode.byte_escape(bytes[index]) else {
                index += 1;
                continue;
            };

            if start < index {
                buffer.push_str(&s[start..index]);
            }
            buffer.push_str(escaped);
            index += 1;
            start = index;
        } else {
            // `index` is always on a char boundary: ASCII steps advance
            // one byte and non-ASCII steps advance by the char's length.
            let ch = s[index..]
                .chars()
                .next()
                .expect("a non-ASCII byte on a char boundary starts a char");
            let Some(escaped) = mode.char_escape(ch) else {
                index += ch.len_utf8();
                continue;
            };

            if start < index {
                buffer.push_str(&s[start..index]);
            }
            match escaped {
                EscapedChar::Str(escaped) => buffer.push_str(escaped),
                EscapedChar::Char(escaped) => buffer.push(escaped),
            }
            index += ch.len_utf8();
            start = index;
        }
    }

    if start < s.len() {
        buffer.push_str(&s[start..]);
    }
}

const RAW_MODE: EscapeMode = EscapeMode {
    space: Some("&#32;"),
    // Raw blocks write apostrophes literally.
    apostrophe: None,
    nul: Some(" "),
    nbsp_char: Some("&nbsp;"),
    nbsp_sentinel: Some("&#160;"),
    stripped_fffd: Some(""),
    text_entities: false,
};

const MATH_MODE: EscapeMode = EscapeMode {
    space: None,
    apostrophe: None,
    nul: Some(" "),
    nbsp_char: Some("&nbsp;"),
    nbsp_sentinel: Some("&#160;"),
    stripped_fffd: Some(""),
    text_entities: false,
};

fn apostrophe_mode(apostrophe: &'static str, preserve_nul: bool) -> EscapeMode {
    EscapeMode {
        space: None,
        apostrophe: Some(apostrophe),
        nul: if preserve_nul { None } else { Some(" ") },
        nbsp_char: None,
        nbsp_sentinel: None,
        stripped_fffd: None,
        text_entities: false,
    }
}

fn text_mode(apostrophe: Option<&'static str>, preserve_nul: bool) -> EscapeMode {
    EscapeMode {
        space: None,
        apostrophe,
        nul: if preserve_nul { None } else { Some(" ") },
        nbsp_char: Some("&nbsp;"),
        nbsp_sentinel: Some("&#160;"),
        stripped_fffd: Some(""),
        text_entities: true,
    }
}

pub fn escape_wikidot_raw(buffer: &mut String, s: &str) {
    escape_mode(buffer, s, RAW_MODE);
}

pub fn escape_wikidot_math(buffer: &mut String, s: &str) {
    escape_mode(buffer, s, MATH_MODE);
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
    escape_mode(buffer, s, apostrophe_mode(apostrophe, preserve_nul));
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
    escape_mode(buffer, s, text_mode(None, false));
}

pub fn escape_wikidot_text_content_preserving_nul(buffer: &mut String, s: &str) {
    escape_mode(buffer, s, text_mode(None, true));
}

pub fn escape_wikidot_attribute(buffer: &mut String, s: &str) {
    escape_mode(
        buffer,
        s,
        EscapeMode {
            nbsp_sentinel: Some("&#160;"),
            stripped_fffd: Some(""),
            ..apostrophe_mode("'", false)
        },
    );
}

pub fn escape_wikidot_iframe_attribute(buffer: &mut String, s: &str) {
    escape_mode(
        buffer,
        s,
        EscapeMode {
            nbsp_char: Some("&nbsp;"),
            ..apostrophe_mode("'", false)
        },
    );
}

pub fn escape_wikidot_attribute_preserving_nul(buffer: &mut String, s: &str) {
    escape_with_apostrophe_mode(buffer, s, "'", true);
}

pub fn escape_wikidot_text(buffer: &mut String, s: &str) {
    escape_mode(buffer, s, text_mode(Some("&#39;"), false));
}

pub fn escape_wikidot_text_preserving_nul(buffer: &mut String, s: &str) {
    escape_mode(buffer, s, text_mode(Some("&#39;"), true));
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

    #[test]
    fn one_pass_escapers_map_sentinels_inline() {
        // Raw: literal sentinels restore, NBSP char and sentinel become
        // entities, the stripped-FFFD sentinel drops, and the guillemet
        // sentinels pass through untouched, as the post-pass shape did.
        let mut buffer = String::new();
        escape_wikidot_raw(&mut buffer, "a\u{a0}b\u{fdd3}c\u{fdd4}d\u{fdd2}e\u{fdd0}f");
        assert_eq!(buffer, "a&nbsp;b&#160;cd\u{2014}e\u{fdd0}f");

        // Math shares the raw sentinel handling without space escaping.
        let mut buffer = String::new();
        escape_wikidot_math(&mut buffer, "x \u{fdd3}\u{fdd4}\u{a0}<");
        assert_eq!(buffer, "x &#160;&nbsp;&lt;");

        // Plain escaping restores literal sentinels but leaves the NBSP
        // sentinel and a literal NBSP character alone.
        let mut buffer = String::new();
        escape(&mut buffer, "a\u{fdd2}b\u{fdd3}c\u{a0}d\0e'f");
        assert_eq!(buffer, "a\u{2014}b\u{fdd3}c\u{a0}d e&#39;f");

        // Attributes additionally map the NBSP sentinel and drop the
        // stripped-FFFD sentinel, but keep a literal NBSP character.
        let mut buffer = String::new();
        escape_wikidot_attribute(&mut buffer, "a\u{fdd3}b\u{fdd4}c\u{a0}d'e");
        assert_eq!(buffer, "a&#160;bc\u{a0}d'e");

        // Iframe attributes map only the literal NBSP character.
        let mut buffer = String::new();
        escape_wikidot_iframe_attribute(&mut buffer, "a\u{a0}b\u{fdd3}c");
        assert_eq!(buffer, "a&nbsp;b\u{fdd3}c");

        // Text modes give guillemet sentinels and literal typography
        // characters entity forms, while literal sentinels restore.
        let mut buffer = String::new();
        escape_wikidot_text(&mut buffer, "\u{fdd0}\u{fdd1}\u{2014}\u{fdd2}");
        assert_eq!(buffer, "&#171;&#187;&#8212;\u{2014}");

        // Text content leaves apostrophes alone.
        let mut buffer = String::new();
        escape_wikidot_text_content(&mut buffer, "a'b\u{2019}");
        assert_eq!(buffer, "a'b&#8217;");
    }
}
