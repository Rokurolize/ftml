/*
 * parsing/rule/impls/entity.rs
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
use entities::ENTITIES;
use std::borrow::Cow;
use std::char;
use std::cmp::Ordering;
use std::sync::LazyLock;

pub const RULE_ENTITY: Rule = Rule {
    name: "entity",
    position: LineRequirement::Any,
    try_consume_fn,
};

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Trying to parse an HTML entity in text");

    let ampersand = parser.current();
    if parser.settings().layout.legacy() || parser.token_slice(ampersand) != "&" {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let remaining = parser.remaining();
    let body_len = match remaining.first() {
        Some(token) if token.token == Token::NumberedItem => 2,
        _ => 1,
    };
    let Some(tokens) = remaining.get(..=body_len) else {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    };
    let (body, semicolon) = (&tokens[..body_len], &tokens[body_len]);
    let adjacent = std::iter::once(ampersand)
        .chain(tokens)
        .zip(tokens)
        .all(|(left, right)| left.span_end() == right.span_start());

    if !adjacent
        || body[body_len - 1].token != Token::Identifier
        || semicolon.token != Token::Other
        || parser.token_slice(semicolon) != ";"
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let entity = parser.full_text().slice_partial(&body[0], semicolon);
    let Some(decoded) = find_entity(entity).filter(|value| is_text_safe(value)) else {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    };

    parser.step_n(body_len + 2)?;
    ok!(Element::Text(decoded))
}

fn is_text_safe(decoded: &str) -> bool {
    decoded.chars().all(|ch| {
        let codepoint = u32::from(ch);
        !ch.is_control()
            && !(0xFDD0..=0xFDEF).contains(&codepoint)
            && codepoint & 0xFFFE != 0xFFFE
    })
}

const HTML401_NAMED_ENTITIES: &[&str] = &[
    "AElig", "Aacute", "Acirc", "Agrave", "Alpha", "Aring", "Atilde", "Auml", "Beta",
    "Ccedil", "Chi", "Dagger", "Delta", "ETH", "Eacute", "Ecirc", "Egrave", "Epsilon",
    "Eta", "Euml", "Gamma", "Iacute", "Icirc", "Igrave", "Iota", "Iuml", "Kappa",
    "Lambda", "Mu", "Ntilde", "Nu", "OElig", "Oacute", "Ocirc", "Ograve", "Omega",
    "Omicron", "Oslash", "Otilde", "Ouml", "Phi", "Pi", "Prime", "Psi", "Rho", "Scaron",
    "Sigma", "THORN", "Tau", "Theta", "Uacute", "Ucirc", "Ugrave", "Upsilon", "Uuml",
    "Xi", "Yacute", "Yuml", "Zeta", "aacute", "acirc", "acute", "aelig", "agrave",
    "alefsym", "alpha", "amp", "and", "ang", "aring", "asymp", "atilde", "auml", "bdquo",
    "beta", "brvbar", "bull", "cap", "ccedil", "cedil", "cent", "chi", "circ", "clubs",
    "cong", "copy", "crarr", "cup", "curren", "dArr", "dagger", "darr", "deg", "delta",
    "diams", "divide", "eacute", "ecirc", "egrave", "empty", "emsp", "ensp", "epsilon",
    "equiv", "eta", "eth", "euml", "euro", "exist", "fnof", "forall", "frac12", "frac14",
    "frac34", "frasl", "gamma", "ge", "gt", "hArr", "harr", "hearts", "hellip", "iacute",
    "icirc", "iexcl", "igrave", "image", "infin", "int", "iota", "iquest", "isin",
    "iuml", "kappa", "lArr", "lambda", "lang", "laquo", "larr", "lceil", "ldquo", "le",
    "lfloor", "lowast", "loz", "lrm", "lsaquo", "lsquo", "lt", "macr", "mdash", "micro",
    "middot", "minus", "mu", "nabla", "nbsp", "ndash", "ne", "ni", "not", "notin",
    "nsub", "ntilde", "nu", "oacute", "ocirc", "oelig", "ograve", "oline", "omega",
    "omicron", "oplus", "or", "ordf", "ordm", "oslash", "otilde", "otimes", "ouml",
    "para", "part", "permil", "perp", "phi", "pi", "piv", "plusmn", "pound", "prime",
    "prod", "prop", "psi", "quot", "rArr", "radic", "rang", "raquo", "rarr", "rceil",
    "rdquo", "real", "reg", "rfloor", "rho", "rlm", "rsaquo", "rsquo", "sbquo", "scaron",
    "sdot", "sect", "shy", "sigma", "sigmaf", "sim", "spades", "sub", "sube", "sum",
    "sup", "sup1", "sup2", "sup3", "supe", "szlig", "tau", "there4", "theta", "thetasym",
    "thinsp", "thorn", "tilde", "times", "trade", "uArr", "uacute", "uarr", "ucirc",
    "ugrave", "uml", "upsih", "upsilon", "uuml", "weierp", "xi", "yacute", "yen", "yuml",
    "zeta", "zwj", "zwnj",
];

static ENTITY_TABLE_SORTED: LazyLock<bool> = LazyLock::new(|| {
    ENTITIES.windows(2).all(|pair| {
        compare_entity_keys(strip_entity(pair[0].entity), strip_entity(pair[1].entity))
            != Ordering::Greater
    })
});

fn compare_entity_keys(left: &str, right: &str) -> Ordering {
    left.bytes()
        .map(|byte| byte.to_ascii_lowercase())
        .cmp(right.bytes().map(|byte| byte.to_ascii_lowercase()))
        .then_with(|| left.cmp(right))
}

fn find_named_entity(entity: &str) -> Option<&'static str> {
    if *ENTITY_TABLE_SORTED {
        return ENTITIES
            .binary_search_by(|entry| {
                compare_entity_keys(strip_entity(entry.entity), entity)
            })
            .ok()
            .map(|index| ENTITIES[index].characters);
    }
    ENTITIES
        .iter()
        .find(|entry| strip_entity(entry.entity) == entity)
        .map(|entry| entry.characters)
}

fn is_html401_named_entity(entity: &str) -> bool {
    HTML401_NAMED_ENTITIES.binary_search(&entity).is_ok()
}

pub(crate) fn decode_semicolon_entities(s: &str) -> Cow<'_, str> {
    let mut output = None;
    let mut start = 0;
    let mut offset = 0;

    while let Some(relative_entity_start) = s[offset..].find('&') {
        let entity_start = offset + relative_entity_start;
        let entity_body_start = entity_start + 1;
        let Some(relative_delim) = s[entity_body_start..].find(['&', ';']) else {
            break;
        };

        let delim_pos = entity_body_start + relative_delim;
        if s.as_bytes()[delim_pos] == b'&' {
            offset = delim_pos;
            continue;
        }
        let entity_end = delim_pos;
        let entity = &s[entity_body_start..entity_end];

        let decoded = if entity.starts_with('#') {
            numeric_entity_parts(entity)
                .and_then(|(digits, radix)| get_char(digits, radix))
                .filter(|value| is_php_decodable_numeric_entity(value))
        } else {
            find_entity(entity).filter(|_| is_html401_named_entity(entity))
        };
        if let Some(decoded) = decoded {
            let output = output.get_or_insert_with(|| String::with_capacity(s.len()));
            output.push_str(&s[start..entity_start]);
            for ch in decoded.chars() {
                output.push(match ch {
                    '\u{FFFE}' | '\u{FFFF}' => '\u{FFFD}',
                    _ => ch,
                });
            }
            start = entity_end + 1;
        }

        offset = entity_end + 1;
    }

    match output {
        Some(mut output) => {
            output.push_str(&s[start..]);
            Cow::Owned(output)
        }
        None => Cow::Borrowed(s),
    }
}

fn numeric_entity_parts(entity: &str) -> Option<(&str, u32)> {
    let body = entity.strip_prefix('#')?;
    let (digits, radix) = match body.strip_prefix(['x', 'X']) {
        Some(hex) => (hex, 16),
        None => (body, 10),
    };
    if digits.is_empty() {
        return None;
    }
    let valid = digits.bytes().all(|byte| {
        if radix == 16 {
            byte.is_ascii_hexdigit()
        } else {
            byte.is_ascii_digit()
        }
    });
    valid.then_some((digits, radix))
}

fn is_php_decodable_numeric_entity(decoded: &str) -> bool {
    decoded.chars().all(|ch| {
        let cp = u32::from(ch);
        cp == 0x09 || cp == 0x0A || (cp >= 0x20 && !(0x7F..=0x9F).contains(&cp))
    })
}

pub(crate) fn find_entity(entity: &str) -> Option<Cow<'_, str>> {
    if let Some(result) = find_named_entity(entity) {
        return Some(cow!(result));
    }

    if let Some(value) = entity.strip_prefix("#x")
        && let Some(result) = get_char(value, 16)
    {
        return Some(result);
    }

    if let Some(value) = entity.strip_prefix('#')
        && let Some(result) = get_char(value, 10)
    {
        return Some(result);
    }

    None
}

fn get_char(value: &str, radix: u32) -> Option<Cow<'_, str>> {
    let codepoint = match u32::from_str_radix(value, radix) {
        Ok(codepoint) => codepoint,
        Err(_) => return None,
    };

    let ch = char::from_u32(codepoint)?;
    Some(Cow::Owned(ch.to_string()))
}

pub(crate) fn strip_entity(mut s: &str) -> &str {
    s = s.trim();

    if let Some(stripped) = s.strip_prefix('&') {
        s = stripped;
    }

    if let Some(stripped) = s.strip_suffix(';') {
        s = stripped;
    }

    s
}

#[test]
fn entity_table_order_supports_binary_search() {
    assert!(*ENTITY_TABLE_SORTED);
    assert_eq!(find_named_entity("Alpha"), Some("Α"));
    assert_eq!(find_named_entity("alpha"), Some("α"));
    assert_eq!(find_named_entity("AMP"), Some("&"));
    assert_eq!(find_named_entity("amp"), Some("&"));
    assert_eq!(find_named_entity("not-an-entity"), None);
}

#[test]
fn test_get_entity() {
    macro_rules! test {
        ($input:expr, $expected:expr $(,)?) => {{
            let actual = find_entity($input);
            let expected = $expected;

            assert_eq!(
                actual, expected,
                "Actual entity string doesn't match expected",
            );
        }};
    }

    test!("", None);

    test!("amp", Some(cow!("&")));
    test!("lt", Some(cow!("<")));
    test!("gt", Some(cow!(">")));
    test!("copy", Some(cow!("\u{a9}")));
    test!("xxxzzz", None);

    test!("#32", Some(cow!(" ")));
    test!("#255", Some(cow!("\u{ff}")));
    test!("#128175", Some(cow!("\u{1f4af}")));
    test!("#2097151", None);

    test!("#x20", Some(cow!(" ")));
    test!("#xff", Some(cow!("\u{ff}")));
    test!("#x1f4af", Some(cow!("\u{1f4af}")));
    test!("#x1fffff", None);
}

#[test]
fn test_get_char() {
    macro_rules! test {
        ($value:expr, $radix:expr, $expected:expr $(,)?) => {{
            let actual = get_char($value, $radix);
            let expected = $expected;

            assert_eq!(
                actual, expected,
                "Actual character value doesn't match expected",
            );
        }};
    }

    test!("32", 10, Some(Cow::Owned(str!(' '))));
    test!("255", 10, Some(Cow::Owned(str!('\u{ff}'))));
    test!("128175", 10, Some(Cow::Owned(str!('\u{1f4af}'))));
    test!("2097151", 10, None);

    test!("20", 16, Some(Cow::Owned(str!(' '))));
    test!("ff", 16, Some(Cow::Owned(str!('\u{ff}'))));
    test!("1f4af", 16, Some(Cow::Owned(str!('\u{1f4af}'))));
    test!("1fffff", 16, None);
}

#[test]
fn test_strip_entity() {
    macro_rules! test {
        ($input:expr, $expected:expr $(,)?) => {{
            let actual = strip_entity($input);
            let expected = $expected;

            assert_eq!(
                actual, expected,
                "Actual stripped entity value didn't match expected",
            );
        }};
    }

    test!("", "");
    test!("abc", "abc");
    test!("legumes1", "legumes1");
    test!("&amp;", "amp");
    test!("&#100;", "#100");
    test!("&xdeadbeef;", "xdeadbeef");

    test!("&amp", "amp");
    test!("amp;", "amp");
    test!("&#100", "#100");
    test!("#100;", "#100");

    test!(" &amp; ", "amp");
}

#[test]
fn decode_semicolon_entities_decodes_complete_valid_entities() {
    assert_eq!(
        decode_semicolon_entities("&copy; &#252; &#8212; &#x2014;"),
        "\u{a9} \u{fc} \u{2014} \u{2014}",
    );
}

#[test]
fn decode_semicolon_entities_preserves_unknown_and_incomplete_entities() {
    assert_eq!(
        decode_semicolon_entities("&copy &not-an-entity; &copy"),
        "&copy &not-an-entity; &copy",
    );
}

#[test]
fn decode_semicolon_entities_advances_to_inner_ampersand() {
    assert_eq!(
        decode_semicolon_entities("&foo&gt;; &gt&gt; &&&lt; &bad&#65;"),
        "&foo>; &gt> &&< &badA",
    );
    assert_eq!(
        decode_semicolon_entities("&abc; &; &#; &#xZ; &#x1234567; &tail"),
        "&abc; &; &#; &#xZ; &#x1234567; &tail",
    );
}

#[test]
fn decode_semicolon_entities_uses_the_html401_name_table() {
    assert_eq!(
        decode_semicolon_entities(
            "&apos; &copy; &CounterClockwiseContourIntegral; &nbsp; &mdash;"
        ),
        "&apos; \u{a9} &CounterClockwiseContourIntegral; \u{a0} \u{2014}",
    );
}

#[test]
fn html401_named_entities_are_sorted_for_binary_search() {
    assert!(
        HTML401_NAMED_ENTITIES
            .windows(2)
            .all(|pair| pair[0] < pair[1])
    );
}

#[cfg(all(test, feature = "html"))]
fn render_entity_html(input: &str, layout: crate::layout::Layout) -> String {
    use crate::data::PageInfo;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
    let tokenization = crate::tokenize(input);
    let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
    assert!(errors.is_empty(), "{input:?}: {errors:?}");
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[cfg(feature = "html")]
#[test]
fn wikijump_text_decodes_complete_entities() {
    use crate::layout::Layout;

    assert_eq!(
        render_entity_html(
            "a&mdash;b &darr; c&nbsp;d &#8212; &#x2014; {{e &copy;}}",
            Layout::Wikijump,
        ),
        "<p>a\u{2014}b \u{2193} c\u{a0}d \u{2014} \u{2014} \
         <code class=\"wj-monospace\">e \u{a9}</code></p>",
    );
}

#[cfg(feature = "html")]
#[test]
fn entity_spellings_stay_escaped_unless_decoded_by_wikijump_text() {
    use crate::layout::Layout;

    assert_eq!(
        render_entity_html(
            "&mdash &bogus; &#X41; &#0; &#x80; &#xFFFE; &Tab;",
            Layout::Wikijump,
        ),
        "<p>&amp;mdash &amp;bogus; &amp;#X41; &amp;#0; &amp;#x80; &amp;#xFFFE; &amp;Tab;</p>",
    );

    assert_eq!(
        render_entity_html("@@&mdash;@@", Layout::Wikijump),
        "<p><span class=\"wj-raw\">&amp;mdash;</span></p>",
    );
    assert_eq!(
        render_entity_html("a&mdash;b {{&copy;}}", Layout::Wikidot),
        "<p>a&amp;mdash;b <tt>&amp;copy;</tt></p>",
    );
}

#[test]
fn decode_semicolon_entities_preserves_zero_and_c0_c1_numeric_entities() {
    assert_eq!(
        decode_semicolon_entities(
            "&#0; &#x0; &#1; &#9; &#10; &#13; &#127; &#160; &#x41;"
        ),
        "&#0; &#x0; &#1; \t \n &#13; &#127; \u{a0} A",
    );
}

#[test]
fn decode_semicolon_entities_rejects_signed_numeric_spellings() {
    assert_eq!(
        decode_semicolon_entities("&#+65; &#x+41; &#-1; &#; &#x;"),
        "&#+65; &#x+41; &#-1; &#; &#x;",
    );
    assert_eq!(decode_semicolon_entities("&#X41; &#xA0;"), "A \u{a0}");
}

#[cfg(test)]
mod targeted_entity_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn legacy_entity_rule_fails() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("&amp;");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser.step().expect("ampersand");
        parser.set_rule(RULE_ENTITY);
        let error = RULE_ENTITY
            .try_consume(&mut parser)
            .expect_err("legacy entity rule fails");
        assert_eq!(error.kind(), ParseErrorKind::RuleFailed);
    }
}
