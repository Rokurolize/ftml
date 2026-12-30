/*
 * render/html/element/highlight.rs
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

//! Syntax highlighting for `[[code]]` blocks in the Wikidot layout.
//!
//! This is a faithful port of the PEAR `Text_Highlighter` engine as deployed
//! on Wikidot, driven by the generated language tables in
//! [`highlight_tables`]. Table contents transcribe the upstream definitions
//! one-to-one. The transcribed snapshot predates upstream's removal of the
//! `javascript` regular-expression-literal region and its addition of the
//! `css` `/* */` comment rule. Both properties are pinned by live Wikidot
//! output.
//!
//! A handful of upstream match rules use PCRE features the `regex` crate
//! cannot express (look-around, backreferences, conditionals). Those rules
//! are replaced in the tables by never-matching placeholders (group counts
//! preserved) and reimplemented as [`HlCustom`] matchers below, mirroring the
//! upstream match semantics exactly.

use regex::bytes::{Regex, RegexBuilder};
use std::collections::HashMap;
use std::sync::{LazyLock, OnceLock};

#[allow(dead_code, unused_imports)]
mod tables {
    include!("highlight_tables.rs");
}

/// Table types shared with the generated [`tables`] module.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HlCustom {
    None,
    PyFuncname,
    CssSelector,
    DtdTagname,
    HtmlTagname,
    PerlQqw,
    PerlQ,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HlCustomEnd {
    CppLine,
    PhpCode,
    DiffNorm,
    CssProp,
}

struct BestRuleMatch {
    start: usize,
    rule_index: usize,
    end: usize,
    groups: Vec<Option<(usize, usize)>>,
}

#[derive(Debug, Clone, Copy)]
pub enum HlEnd {
    Pattern(&'static str),
    Custom(HlCustomEnd),
}

#[derive(Debug, Clone, Copy)]
pub struct HlRule {
    pub pattern: &'static str,
    pub groups: usize,
    pub custom: HlCustom,
    pub target: i32,
    pub remember: bool,
    pub delim: &'static str,
    pub inner: &'static str,
    pub parts: Option<&'static [(usize, &'static str)]>,
    pub keywords: Option<&'static [(&'static str, &'static str)]>,
}

#[derive(Debug, Clone, Copy)]
pub struct HlLang {
    pub def_class: &'static str,
    pub kwmap: &'static [(&'static str, &'static str)],
    pub disabled: &'static [&'static str],
    pub ends: &'static [(i32, HlEnd)],
    pub states: &'static [(i32, &'static [HlRule])],
}

/// Preprocesses a trimmed code body exactly like the upstream renderer:
/// CRLF/CR normalization, empty lines become a single space (some browsers
/// refuse to display empty lines), tab expansion, and a trailing trim.
fn preprocess(body: &str, tabsize: usize) -> String {
    let step = body.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(step.len());
    for (index, line) in step.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        if line.is_empty() {
            out.push(' ');
        } else {
            out.push_str(line);
        }
    }
    let expanded = out.replace('\t', &" ".repeat(tabsize));
    trim_end(&expanded).to_string()
}

fn trim_end(text: &str) -> &str {
    let bytes = text.as_bytes();
    let mut end = bytes.len();
    while end > 0 {
        match bytes[end - 1] {
            b' ' | b'\t' | b'\n' | b'\r' | b'\0' | 0x0B => end -= 1,
            _ => break,
        }
    }
    &text[..end]
}

const CLASS_MAP: &[(&str, &str)] = &[
    ("code", "hl-code"),
    ("identifier", "hl-identifier"),
    ("reserved", "hl-reserved"),
    ("number", "hl-number"),
    ("brackets", "hl-brackets"),
    ("quotes", "hl-quotes"),
    ("string", "hl-string"),
    ("special", "hl-special"),
    ("comment", "hl-comment"),
    ("mlcomment", "hl-mlcomment"),
    ("inlinetags", "hl-inlinetags"),
    ("var", "hl-var"),
    ("types", "hl-types"),
    ("prepro", "hl-prepro"),
    ("url", "hl-url"),
    ("inlinedoc", "hl-inlinedoc"),
    ("default", "hl-default"),
    ("builtin", "hl-builtin"),
];

fn full_class_name(class: &str) -> String {
    for (key, full) in CLASS_MAP {
        if *key == class {
            return full.to_string();
        }
    }
    format!("hl-{class}")
}

struct CompiledState {
    regex: OnceLock<Option<Regex>>,
}

enum CompiledEnd {
    Pattern(&'static str, OnceLock<Regex>),
    Custom(HlCustomEnd),
}

struct CompiledLang {
    states: HashMap<i32, CompiledState>,
    ends: HashMap<i32, CompiledEnd>,
    keywords: HashMap<(&'static str, &'static str), OnceLock<Regex>>,
    def_class: &'static str,
    kwmap: HashMap<&'static str, &'static str>,
    disabled: Vec<&'static str>,
    tabsize: usize,
}

/// Strips the PCRE `/.../modifiers` delimiters from an upstream keyword
/// pattern. Upstream stores keywords as `preg_match` literals such as
/// `/^(if|else)$/`; the `regex` crate has no delimiters, so the slashes are
/// removed here (keeping the tables byte-faithful to upstream) and any
/// trailing modifiers are re-applied as an inline flag group.
fn strip_preg_delimiters(pattern: &str) -> String {
    let Some(without_open) = pattern.strip_prefix('/') else {
        return pattern.to_string();
    };
    let Some(end) = without_open.rfind('/') else {
        return pattern.to_string();
    };
    let (body, modifiers) = without_open.split_at(end);
    let modifiers = &modifiers[1..];
    if modifiers.is_empty() {
        return body.to_string();
    }
    let mut flags = String::from("(?");
    for ch in modifiers.chars() {
        if matches!(ch, 'i' | 'm' | 's' | 'x') {
            flags.push(ch);
        }
    }
    flags.push(')');
    format!("{flags}{body}")
}

fn compile_keywords(
    lang: &'static HlLang,
    map: &mut HashMap<(&'static str, &'static str), OnceLock<Regex>>,
) {
    for (_, rules) in lang.states {
        for rule in *rules {
            if let Some(groups) = rule.keywords {
                for (group, pattern) in groups {
                    map.entry((*group, *pattern)).or_insert_with(OnceLock::new);
                }
            }
        }
    }
}

fn compile_lang(lang: &'static HlLang) -> CompiledLang {
    let mut states = HashMap::new();
    for (state_id, _rules) in lang.states {
        states.insert(
            *state_id,
            CompiledState {
                regex: OnceLock::new(),
            },
        );
    }
    let mut ends = HashMap::with_capacity(lang.ends.len());
    for (state_id, end) in lang.ends {
        let compiled = match end {
            HlEnd::Pattern(pattern) => CompiledEnd::Pattern(pattern, OnceLock::new()),
            HlEnd::Custom(id) => CompiledEnd::Custom(*id),
        };
        ends.insert(*state_id, compiled);
    }
    let mut keywords = HashMap::new();
    compile_keywords(lang, &mut keywords);
    CompiledLang {
        states,
        ends,
        keywords,
        def_class: lang.def_class,
        kwmap: lang.kwmap.iter().copied().collect(),
        disabled: lang.disabled.to_vec(),
        tabsize: 4,
    }
}

struct CustomHit {
    start: usize,
    end: usize,
    groups: Vec<Option<(usize, usize)>>,
}

fn next_boundary(text: &str, mut pos: usize) -> usize {
    let len = text.len();
    while pos < len && !text.is_char_boundary(pos) {
        pos += 1;
    }
    pos
}

fn prev_byte_is(text: &str, pos: usize, byte: u8) -> bool {
    pos > 0 && text.as_bytes()[pos - 1] == byte
}

/// Compiles one highlight pattern in the upstream engine's byte mode.
///
/// Text_Highlighter runs PCRE over byte strings without the `u` flag, so
/// `\w`, `\d`, `\s` and case folding are ASCII-only; a UTF-8-aware
/// compilation would fold non-ASCII text into identifier/keyword runs that
/// live leaves unclassified (e.g. `x変数` is `x` plus a code gap).
fn compile_pattern(pattern: &str) -> Regex {
    RegexBuilder::new(pattern)
        .unicode(false)
        .build()
        .expect("invalid highlight pattern")
}

fn py_ident_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| compile_pattern("(?i)[a-z_]\\w*"));
    &RE
}

fn dtd_tag_re() -> &'static Regex {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| compile_pattern("!(ENTITY|ATTLIST|ELEMENT|NOTATION)\\b"));
    &RE
}

fn html_tag_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| compile_pattern("(?i)[\\w\\-\\:]+"));
    &RE
}

fn css_selector_re() -> &'static Regex {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| compile_pattern("(?i)((\\.|#)?[a-z]+[a-z\\d\\-]*|(\\*))"));
    &RE
}

fn diff_norm_re() -> &'static Regex {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| compile_pattern("(?m)^[ad]\\d+\\s\\d+"));
    &RE
}

fn is_perl_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C)
}

fn find_py_funcname(text: &str, pos: usize) -> Option<CustomHit> {
    let re = py_ident_re();
    let bytes = text.as_bytes();
    let mut search = pos;
    loop {
        let found = re.find_at(text.as_bytes(), search)?;
        let mut next = found.end();
        while next < bytes.len() && is_perl_space(bytes[next]) {
            next += 1;
        }
        if next < bytes.len() && bytes[next] == b'(' {
            return Some(CustomHit {
                start: found.start(),
                end: found.end(),
                groups: vec![Some((found.start(), found.end()))],
            });
        }
        search = next_boundary(text, found.start() + 1);
        if search >= bytes.len() {
            return None;
        }
    }
}

fn find_dtd_tagname(text: &str, pos: usize) -> Option<CustomHit> {
    let re = dtd_tag_re();
    let mut search = pos;
    loop {
        let caps = re.captures_at(text.as_bytes(), search)?;
        let whole = caps.get(0).expect("regex whole match");
        if prev_byte_is(text, whole.start(), b'<') {
            let inner = caps.get(1).map(|m| (m.start(), m.end()));
            return Some(CustomHit {
                start: whole.start(),
                end: whole.end(),
                groups: vec![Some((whole.start(), whole.end())), inner],
            });
        }
        search = next_boundary(text, whole.start() + 1);
        debug_assert!(search < text.len());
    }
}

fn find_html_tagname(text: &str, pos: usize) -> Option<CustomHit> {
    let re = html_tag_re();
    let bytes = text.as_bytes();
    let mut search = pos;
    loop {
        let found = re.find_at(text.as_bytes(), search)?;
        if found.start() > 0 && matches!(bytes[found.start() - 1], b'<' | b'/' | b'?') {
            return Some(CustomHit {
                start: found.start(),
                end: found.end(),
                groups: vec![Some((found.start(), found.end()))],
            });
        }
        search = next_boundary(text, found.start() + 1);
        if search >= text.len() {
            return None;
        }
    }
}

fn is_css_name_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'-'
}

fn find_css_selector(text: &str, pos: usize) -> Option<CustomHit> {
    let re = css_selector_re();
    let bytes = text.as_bytes();
    let mut search = pos;
    loop {
        let found = re.find_at(text.as_bytes(), search)?;
        let end = found.end();
        let star = end - found.start() == 1 && bytes[found.start()] == b'*';
        let guard1 = star || end >= bytes.len() || !is_css_name_continue(bytes[end]);
        debug_assert!(guard1);
        let mut guard2 = true;
        let mut cursor = end;
        while cursor < bytes.len() && is_perl_space(bytes[cursor]) {
            cursor += 1;
        }
        if cursor < bytes.len() && bytes[cursor] == b':' {
            cursor += 1;
            if cursor < bytes.len()
                && (is_perl_space(bytes[cursor]) || bytes[cursor] == b'{')
            {
                guard2 = false;
            }
        }
        if guard2 {
            return Some(CustomHit {
                start: found.start(),
                end: found.end(),
                groups: vec![Some((found.start(), found.end()))],
            });
        }
        search = next_boundary(text, found.start() + 1);
        if search >= text.len() {
            unreachable!();
        }
    }
}

/// PEAR's combined Perl alternation uses ungreedy whitespace and its
/// conditional backreferences point outside the quote rule (REFCORR377).
fn find_perl_qquote(text: &str, pos: usize, two_letter: bool) -> Option<CustomHit> {
    let bytes = text.as_bytes();
    for (offset, _) in text[pos..].match_indices('q') {
        let start = pos + offset;
        if start > 0
            && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_')
        {
            continue;
        }
        let mut delimiter = start + 1;
        if two_letter {
            if !matches!(bytes.get(delimiter), Some(b'w' | b'q')) {
                continue;
            }
            delimiter += 1;
        }
        let end = delimiter + text[delimiter..].chars().next()?.len_utf8();
        return Some(CustomHit {
            start,
            end,
            groups: vec![
                Some((start, end)),
                Some((start, end)),
                Some((delimiter, end)),
            ],
        });
    }
    None
}

fn find_custom(id: HlCustom, text: &str, pos: usize) -> Option<CustomHit> {
    match id {
        HlCustom::None => None,
        HlCustom::PyFuncname => find_py_funcname(text, pos),
        HlCustom::CssSelector => find_css_selector(text, pos),
        HlCustom::DtdTagname => find_dtd_tagname(text, pos),
        HlCustom::HtmlTagname => find_html_tagname(text, pos),
        HlCustom::PerlQqw => find_perl_qquote(text, pos, true),
        HlCustom::PerlQ => find_perl_qquote(text, pos, false),
    }
}

fn find_cpp_line_end(text: &str, pos: usize) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut cursor = pos;
    loop {
        match bytes[cursor..].iter().position(|&b| b == b'\n') {
            Some(offset) => {
                let end = cursor + offset;
                if end > 0 && bytes[end - 1] == b'\\' {
                    cursor = end + 1;
                    continue;
                }
                return Some((end, end));
            }
            None => {
                let end = bytes.len();
                if end > pos && bytes[end - 1] == b'\\' {
                    return None;
                }
                return Some((end, end));
            }
        }
    }
}

fn find_php_code_end(text: &str, pos: usize) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let line_end = bytes[pos..]
        .iter()
        .position(|&b| b == b'\n')
        .map(|offset| pos + offset)
        .unwrap_or(bytes.len());
    let mut tag_end = None;
    let mut cursor = pos;
    while cursor + 1 < bytes.len() {
        if bytes[cursor] == b'?' && bytes[cursor + 1] == b'>' {
            tag_end = Some(cursor);
            break;
        }
        cursor += 1;
    }
    let end = match tag_end {
        Some(tag) if tag < line_end => tag,
        _ => line_end,
    };
    Some((end, end))
}

fn find_diff_norm_end(text: &str, pos: usize) -> Option<(usize, usize)> {
    diff_norm_re()
        .find_at(text.as_bytes(), pos)
        .map(|m| (m.start(), m.start()))
}

fn find_css_prop_end(text: &str, pos: usize) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut cursor = pos;
    while cursor < bytes.len() {
        if bytes[cursor] == b';' || bytes[cursor] == b'}' {
            return Some((cursor, cursor));
        }
        cursor += 1;
    }
    None
}

fn find_custom_end(id: HlCustomEnd, text: &str, pos: usize) -> Option<(usize, usize)> {
    match id {
        HlCustomEnd::CppLine => find_cpp_line_end(text, pos),
        HlCustomEnd::PhpCode => find_php_code_end(text, pos),
        HlCustomEnd::DiffNorm => find_diff_norm_end(text, pos),
        HlCustomEnd::CssProp => find_css_prop_end(text, pos),
    }
}

fn matching_brackets(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            '(' => ')',
            ')' => '(',
            '<' => '>',
            '>' => '<',
            '[' => ']',
            ']' => '[',
            '{' => '}',
            '}' => '{',
            _ => ch,
        })
        .collect()
}

struct Frame {
    state: i32,
    last_delim: &'static str,
    last_inner: &'static str,
    end: EndState,
}

enum EndState {
    Top,
    State(Regex),
    Custom(HlCustomEnd),
    Remember(Regex),
}

struct RuleHit {
    start: usize,
    end: usize,
    groups: Vec<Option<(usize, usize)>>,
}

fn group_text<'t>(
    text: &'t str,
    groups: &[Option<(usize, usize)>],
    index: usize,
) -> &'t str {
    match groups.get(index).copied().flatten() {
        Some((start, end)) => text.get(start..end).unwrap_or(""),
        None => "",
    }
}

/// Substitutes `%k%` / `%bk%` in a remember-endpattern, exactly like the
/// upstream tokenizer.
fn substitute_end(
    pattern: &str,
    text: &str,
    groups: &[Option<(usize, usize)>],
    count: usize,
) -> String {
    let mut out = pattern.to_string();
    for k in 0..=count {
        let value = group_text(text, groups, k);
        out = out.replace(&format!("%{k}%"), &regex::escape(value));
        out = out.replace(
            &format!("%b{k}%"),
            &regex::escape(&matching_brackets(value)),
        );
    }
    out
}

fn find_rule(
    table_rules: &[HlRule],
    state: &CompiledState,
    text: &str,
    pos: usize,
) -> Option<(usize, RuleHit)> {
    let mut best: Option<BestRuleMatch> = None;
    let mut consider = |rule_index: usize,
                        start: usize,
                        end: usize,
                        groups: Vec<Option<(usize, usize)>>| {
        // Byte-oriented matching mirrors the upstream engine, but emitted
        // text must stay on character boundaries for slicing.
        if !text.is_char_boundary(start) || !text.is_char_boundary(end) {
            return;
        }
        let replace = match &best {
            None => true,
            Some(best) => {
                start < best.start
                    || (start == best.start && rule_index < best.rule_index)
            }
        };
        if replace {
            best = Some(BestRuleMatch {
                start,
                rule_index,
                end,
                groups,
            });
        }
    };
    let state_regex = state.regex.get_or_init(|| {
        let mut alts = Vec::with_capacity(table_rules.len());
        for rule in table_rules.iter() {
            alts.push(format!("(?:{})", rule.pattern));
        }
        if alts.is_empty() {
            None
        } else {
            Some(compile_pattern(&format!("(?:{})", alts.join("|"))))
        }
    });
    if let Some(re) = state_regex
        && let Some(caps) = re.captures_at(text.as_bytes(), pos)
    {
        let mut offset = 0;
        for (rule_index, rule) in table_rules.iter().enumerate() {
            let mut found = None;
            for group in 1..=rule.groups {
                if let Some(m) = caps.get(offset + group) {
                    found = Some((m, group));
                    break;
                }
            }
            if let Some((m, _)) = found {
                // Capture layout mirrors the upstream engine: index 0 is
                // the rule's whole match, and indexes 1.. are the rule's
                // INNER groups (the outer wrapper is not addressable).
                // The rule occupies `rule.groups` captures starting at
                // `offset + 1` (outer first, then inners).
                let mut groups = vec![None; rule.groups + 1];
                groups[0] = Some((m.start(), m.end()));
                for g in 1..rule.groups {
                    groups[g] = caps.get(offset + g + 1).map(|m| (m.start(), m.end()));
                }
                consider(rule_index, m.start(), m.end(), groups);
                break;
            }
            offset += rule.groups;
        }
    }
    for (rule_index, rule) in table_rules.iter().enumerate() {
        if let Some(hit) = find_custom(rule.custom, text, pos) {
            consider(rule_index, hit.start, hit.end, hit.groups);
        }
    }
    best.map(|best| {
        (
            best.rule_index,
            RuleHit {
                start: best.start,
                end: best.end,
                groups: best.groups,
            },
        )
    })
}

fn find_end(end: &EndState, text: &str, pos: usize) -> Option<(usize, usize)> {
    let found = match end {
        EndState::Top => None,
        EndState::State(re) => re
            .find_at(text.as_bytes(), pos)
            .map(|m| (m.start(), m.end())),
        EndState::Custom(id) => find_custom_end(*id, text, pos),
        EndState::Remember(re) => re
            .find_at(text.as_bytes(), pos)
            .map(|m| (m.start(), m.end())),
    };
    // Byte-oriented matching mirrors the upstream engine, but emitted text
    // must stay on character boundaries for slicing.
    found.filter(|(start, end)| {
        text.is_char_boundary(*start) && text.is_char_boundary(*end)
    })
}

#[derive(Debug)]
struct RawToken {
    class: &'static str,
    start: usize,
    end: usize,
}

fn resolve_remember_end(
    table: &HlLang,
    rule: &HlRule,
    text: &str,
    groups: &[Option<(usize, usize)>],
) -> EndState {
    let source = match table.ends.iter().find(|(id, _)| *id == rule.target) {
        Some((_, HlEnd::Pattern(pattern))) => *pattern,
        _ => "",
    };
    let substituted = substitute_end(source, text, groups, rule.groups.saturating_sub(1));
    EndState::Remember(compile_pattern(&format!("(?:{substituted})")))
}

fn emit_rule_parts(
    rule: &HlRule,
    hit: &RuleHit,
    emit: &mut impl FnMut(&'static str, usize, usize),
) {
    let Some(parts) = rule.parts else {
        return;
    };
    let mut partpos = hit.start;
    for group in 1..rule.groups {
        let span = hit.groups.get(group).copied().flatten();
        let Some((start, stop)) = span else {
            continue;
        };
        if let Some(class) = parts
            .iter()
            .find(|(index, _)| *index == group)
            .map(|(_, class)| *class)
        {
            if start > partpos {
                emit(rule.inner, partpos, start);
            }
            emit(class, start, stop);
        }
        partpos = stop;
    }
    emit(rule.inner, partpos, hit.end);
}

fn resolve_keyword_class(
    compiled: &CompiledLang,
    rule: &HlRule,
    text: &str,
    groups: &[Option<(usize, usize)>],
) -> &'static str {
    let mut class = rule.inner;
    let Some(keywords) = rule.keywords else {
        return class;
    };
    let whole = group_text(text, groups, 0);
    for (group, pattern) in keywords {
        if compiled.disabled.iter().any(|d| d == group) {
            continue;
        }
        if let Some(slot) = compiled.keywords.get(&(*group, *pattern))
            && slot
                .get_or_init(|| {
                    let stripped = strip_preg_delimiters(pattern);
                    compile_pattern(&format!("(?:{stripped})"))
                })
                .is_match(whole.as_bytes())
        {
            class = compiled.kwmap.get(group).copied().unwrap_or(class);
            break;
        }
    }
    class
}

fn tokenize(compiled: &CompiledLang, table: &HlLang, text: &str) -> Vec<RawToken> {
    let mut out = Vec::new();
    // Zero-width tokens are kept: they render nothing but they are region
    // boundaries in the live output, and the live renderer never joins spans
    // across one (see merge_tokens).
    let mut emit = |class: &'static str, start: usize, end: usize| {
        out.push(RawToken { class, start, end });
    };
    let state_rules = |state: i32| -> &'static [HlRule] {
        table
            .states
            .iter()
            .find(|(id, _)| *id == state)
            .map(|(_, rules)| *rules)
            .unwrap_or(&[])
    };
    let state_end = |state: i32| -> EndState {
        match compiled.ends.get(&state) {
            None => EndState::Top,
            Some(CompiledEnd::Pattern(pattern, compiled_end)) => EndState::State(
                compiled_end
                    .get_or_init(|| compile_pattern(&format!("(?:{pattern})")))
                    .clone(),
            ),
            Some(CompiledEnd::Custom(id)) => EndState::Custom(*id),
        }
    };
    let mut state: i32 = -1;
    let mut pos = 0;
    let mut last_inner = compiled.def_class;
    let mut last_delim = compiled.def_class;
    let mut end = EndState::Top;
    let mut stack: Vec<Frame> = Vec::new();
    let len = text.len();
    loop {
        if pos >= len {
            break;
        }
        let compiled_state = match compiled.states.get(&state) {
            Some(state) => state,
            None => {
                emit(last_inner, pos, len);
                break;
            }
        };
        let rules = state_rules(state);
        let (endpos, endlen) = find_end(&end, text, pos)
            .map(|(start, stop)| (start, stop - start))
            .unwrap_or((usize::MAX, 0));
        let hit = find_rule(rules, compiled_state, text, pos);
        let rule_wins = match &hit {
            Some((_, hit)) => endpos == usize::MAX || hit.start < endpos,
            None => false,
        };
        if let Some((rule_index, hit)) = hit.filter(|_| rule_wins) {
            if hit.start == hit.end {
                // Zero-width rule matches cannot advance; the upstream
                // engine would spin here. Consume one character as gap so
                // tokenization always terminates.
                let next = next_boundary(text, pos + 1);
                emit(last_inner, pos, next);
                pos = next;
                continue;
            }
            let rule = &rules[rule_index];
            if hit.start > pos {
                emit(last_inner, pos, hit.start);
            }
            if rule.target != -1 {
                emit(rule.delim, hit.start, hit.end);
                let new_end = if rule.remember {
                    resolve_remember_end(table, rule, text, &hit.groups)
                } else {
                    state_end(rule.target)
                };
                stack.push(Frame {
                    state,
                    last_delim,
                    last_inner,
                    end: std::mem::replace(&mut end, EndState::Top),
                });
                end = new_end;
                state = rule.target;
                last_inner = rule.inner;
                last_delim = rule.delim;
                pos = hit.end;
            } else {
                if rule.parts.is_some() {
                    emit_rule_parts(rule, &hit, &mut emit);
                } else if rule.keywords.is_some() {
                    emit(
                        resolve_keyword_class(compiled, rule, text, &hit.groups),
                        hit.start,
                        hit.end,
                    );
                } else {
                    emit(rule.inner, hit.start, hit.end);
                }
                pos = hit.end;
            }
        } else if endpos != usize::MAX {
            if endpos > pos {
                emit(last_inner, pos, endpos);
            }
            emit(last_delim, endpos, endpos + endlen);
            match stack.pop() {
                Some(frame) => {
                    state = frame.state;
                    last_delim = frame.last_delim;
                    last_inner = frame.last_inner;
                    end = frame.end;
                }
                None => {
                    unreachable!("syntax stack non-empty on region end");
                }
            }
            pos = endpos + endlen;
        } else {
            emit(last_inner, pos, len);
            break;
        }
    }
    out
}

fn merge_tokens(tokens: &[RawToken]) -> Vec<(&'static str, usize, usize)> {
    let mut merged: Vec<(&'static str, usize, usize)> = Vec::with_capacity(tokens.len());
    let mut joinable = false;
    for token in tokens {
        if token.start >= token.end {
            // A zero-width token (a zero-width region end, such as the CSS
            // property-value end before a semicolon) emits nothing, but live
            // never joins two same-class spans across it. Break the run and
            // skip the token itself.
            joinable = false;
            continue;
        }
        if joinable
            && let Some(last) = merged.last_mut()
            && last.0 == token.class
            && last.2 == token.start
        {
            last.2 = token.end;
            continue;
        }
        merged.push((token.class, token.start, token.end));
        joinable = true;
    }
    merged
}

macro_rules! language {
    ($name:ident, $module:ident) => {
        fn $name() -> &'static CompiledLang {
            static COMPILED: OnceLock<CompiledLang> = OnceLock::new();
            COMPILED.get_or_init(|| compile_lang(&tables::$module::LANG))
        }
    };
}

language!(compiled_cpp, cpp);
language!(compiled_css, css);
language!(compiled_diff, diff);
language!(compiled_dtd, dtd);
language!(compiled_html, html);
language!(compiled_java, java);
language!(compiled_javascript, javascript);
language!(compiled_perl, perl);
language!(compiled_php, php);
language!(compiled_python, python);
language!(compiled_ruby, ruby);
language!(compiled_sql, sql);
language!(compiled_xml, xml);

fn compiled(language: &str) -> Option<&'static CompiledLang> {
    match language {
        "cpp" => Some(compiled_cpp()),
        "css" => Some(compiled_css()),
        "diff" => Some(compiled_diff()),
        "dtd" => Some(compiled_dtd()),
        "html" | "xhtml" => Some(compiled_html()),
        "java" => Some(compiled_java()),
        "javascript" => Some(compiled_javascript()),
        "perl" => Some(compiled_perl()),
        "php" => Some(compiled_php()),
        "python" => Some(compiled_python()),
        "ruby" => Some(compiled_ruby()),
        "sql" => Some(compiled_sql()),
        "xml" => Some(compiled_xml()),
        _ => None,
    }
}

/// Escapes plain (unhighlighted) code bodies for the Wikidot layout the way
/// live does: `&`, `<`, `>`, and `"` are escaped, while `'` is left as-is.
/// (The shared escaped-content path would render `'` as `&#39;`, which live
/// never emits inside code.)
pub fn escape_wikidot_code(contents: &str) -> String {
    let mut out = String::with_capacity(contents.len());
    for ch in contents.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Whether Wikidot maps a `[[code]]` type to a Text_Highlighter language.
///
/// Live keeps an empty `hl-main` wrapper for such a type even when the body
/// is empty, while plain and unmapped types render no inner markup at all.
pub fn is_highlighted_language(language: &str) -> bool {
    compiled(language).is_some()
}

/// Highlights a trimmed code body for a Wikidot `[[code]]` language.
///
/// Returns `None` when the language has no highlighter (plain rendering),
/// mirroring upstream behavior for unmapped `type` values.
pub fn highlight_code(language: &str, body: &str) -> Option<String> {
    let compiled = compiled(language)?;
    let processed = preprocess(body, compiled.tabsize);
    let tokens = tokenize(compiled, table_for(language)?, &processed);
    let mut html = String::new();
    for (class, start, end) in merge_tokens(&tokens) {
        let text = processed.get(start..end).unwrap_or("");
        html.push_str(&format!(
            "<span class=\"{}\">{}</span>",
            full_class_name(class),
            escape_wikidot_code(text)
        ));
    }
    Some(html)
}

fn table_for(language: &str) -> Option<&'static HlLang> {
    match language {
        "cpp" => Some(&tables::cpp::LANG),
        "css" => Some(&tables::css::LANG),
        "diff" => Some(&tables::diff::LANG),
        "dtd" => Some(&tables::dtd::LANG),
        "html" | "xhtml" => Some(&tables::html::LANG),
        "java" => Some(&tables::java::LANG),
        "javascript" => Some(&tables::javascript::LANG),
        "perl" => Some(&tables::perl::LANG),
        "php" => Some(&tables::php::LANG),
        "python" => Some(&tables::python::LANG),
        "ruby" => Some(&tables::ruby::LANG),
        "sql" => Some(&tables::sql::LANG),
        "xml" => Some(&tables::xml::LANG),
        _ => None,
    }
}

#[cfg(test)]
mod emission_properties {
    use super::{
        compiled, highlight_code, is_highlighted_language, preprocess, table_for,
        tokenize,
    };

    include!("../../../verification/render/emission/highlight.rs");
}

#[cfg(test)]
mod matcher_tests {
    use super::*;

    #[test]
    fn keyword_pattern_delimiters_and_flags() {
        for (source, expected) in [
            ("word", "word"),
            ("/word", "/word"),
            ("/word/", "word"),
            ("/a/b/imsxu", "(?imsx)a/b"),
        ] {
            assert_eq!(strip_preg_delimiters(source), expected);
        }
        assert_eq!(full_class_name("custom"), "hl-custom");
        assert!(table_for("unknown").is_none());
    }

    #[test]
    fn refcorr377_dtd_capture_offsets() {
        let input = "<!ELEMENT a (#PCDATA)>\n<!ENTITY b \"v\">\n<!ATTLIST a id ID #REQUIRED>\n<!NOTATION n SYSTEM \"n\">\n!ELEMENT";
        let mut cursor = 0;
        for tag in ["ELEMENT", "ENTITY", "ATTLIST", "NOTATION"] {
            let hit = find_custom(HlCustom::DtdTagname, input, cursor).unwrap();
            assert_eq!(group_text(input, &hit.groups, 1), tag);
            assert_eq!(input.as_bytes()[hit.start - 1], b'<');
            cursor = hit.end;
        }
        assert!(find_custom(HlCustom::DtdTagname, input, cursor).is_none());
        assert_eq!(next_boundary("é", 1), 2);
        assert_eq!(matching_brackets("()<>[]{}"), ")(><][}{");
    }

    #[test]
    fn refcorr377_cpp_continuation_offsets() {
        let input = "// first\\\nnext\n// tail\\";
        let end = input.rfind('\n').unwrap();
        assert_eq!(find_cpp_line_end(input, 0), Some((end, end)));
        assert_eq!(find_cpp_line_end(input, end + 1), None);
    }

    #[test]
    fn custom_matcher_and_end_helpers_cover_empty_and_rejection_paths() {
        assert!(find_html_tagname("x", 0).is_none());
        assert_eq!(find_css_prop_end("color: red", 0), None);

        let table = HlLang {
            def_class: "code",
            kwmap: &[],
            disabled: &[],
            ends: &[],
            states: &[],
        };
        let rule = HlRule {
            pattern: "x",
            groups: 1,
            custom: HlCustom::None,
            target: 0,
            remember: true,
            delim: "",
            inner: "code",
            parts: None,
            keywords: None,
        };
        let end = resolve_remember_end(&table, &rule, "x", &[]);
        let _ = find_end(&end, "x", 0);
    }

    #[test]
    fn rule_part_emission_skips_missing_parts_and_spans() {
        static PARTS_ONE: [(usize, &str); 1] = [(1, "string")];
        static PARTS_TWO: [(usize, &str); 1] = [(2, "string")];

        let rule = HlRule {
            pattern: "x",
            groups: 2,
            custom: HlCustom::None,
            target: -1,
            remember: false,
            delim: "",
            inner: "inner",
            parts: None,
            keywords: None,
        };
        let hit = RuleHit {
            start: 0,
            end: 2,
            groups: vec![Some((0, 2)), Some((0, 2))],
        };
        emit_rule_parts(&rule, &hit, &mut |_, _, _| {});

        let rule = HlRule {
            parts: Some(&PARTS_ONE),
            ..rule
        };
        let hit_missing = RuleHit {
            start: 0,
            end: 2,
            groups: vec![Some((0, 2)), None],
        };
        let mut emitted = Vec::new();
        emit_rule_parts(&rule, &hit_missing, &mut |class, start, end| {
            emitted.push((class, start, end));
        });
        assert_eq!(emitted, vec![("inner", 0, 2)]);

        let hit_equal = RuleHit {
            start: 0,
            end: 2,
            groups: vec![Some((0, 2)), Some((0, 2))],
        };
        let mut emitted = Vec::new();
        emit_rule_parts(&rule, &hit_equal, &mut |class, start, end| {
            emitted.push((class, start, end));
        });
        assert_eq!(emitted, vec![("string", 0, 2), ("inner", 2, 2)],);

        let hit_after = RuleHit {
            start: 0,
            end: 2,
            groups: vec![Some((0, 2)), Some((1, 2))],
        };
        let mut emitted = Vec::new();
        emit_rule_parts(&rule, &hit_after, &mut |class, start, end| {
            emitted.push((class, start, end));
        });
        assert_eq!(
            emitted,
            vec![("inner", 0, 1), ("string", 1, 2), ("inner", 2, 2)],
        );

        let rule_unmatched = HlRule {
            parts: Some(&PARTS_TWO),
            ..rule
        };
        let mut emitted = Vec::new();
        emit_rule_parts(&rule_unmatched, &hit_after, &mut |class, start, end| {
            emitted.push((class, start, end));
        });
        assert_eq!(emitted, vec![("inner", 2, 2)]);

        let compiled = CompiledLang {
            states: HashMap::new(),
            ends: HashMap::new(),
            keywords: HashMap::new(),
            def_class: "code",
            kwmap: HashMap::new(),
            disabled: Vec::new(),
            tabsize: 4,
        };
        let keywordless = HlRule {
            keywords: None,
            ..rule_unmatched
        };
        assert_eq!(
            resolve_keyword_class(&compiled, &keywordless, "x", &[]),
            "inner",
        );
    }

    #[test]
    fn find_rule_rejects_matches_inside_multibyte_character_boundaries() {
        let rule = HlRule {
            pattern: "(.)",
            groups: 1,
            custom: HlCustom::None,
            target: -1,
            remember: false,
            delim: "",
            inner: "code",
            parts: None,
            keywords: None,
        };
        let state = CompiledState {
            regex: OnceLock::from(Some(compile_pattern("(.)"))),
        };
        assert!(find_rule(&[rule], &state, "é", 0).is_none());
    }

    #[test]
    fn synthetic_tokenizer_tables_cover_missing_state_and_zero_width_matches() {
        static CONSUMED_RULES: [HlRule; 1] = [HlRule {
            pattern: "((a))",
            groups: 2,
            custom: HlCustom::None,
            target: 0,
            remember: false,
            delim: "delim",
            inner: "inner",
            parts: None,
            keywords: None,
        }];
        static CONSUMED_STATES: [(i32, &[HlRule]); 1] = [(-1, &CONSUMED_RULES)];
        static CONSUMED_LANG: HlLang = HlLang {
            def_class: "code",
            kwmap: &[],
            disabled: &[],
            ends: &[],
            states: &CONSUMED_STATES,
        };
        static EMPTY_RULES: [HlRule; 1] = [HlRule {
            pattern: "()",
            groups: 1,
            custom: HlCustom::None,
            target: -1,
            remember: false,
            delim: "",
            inner: "zero",
            parts: None,
            keywords: None,
        }];
        static EMPTY_STATES: [(i32, &[HlRule]); 1] = [(-1, &EMPTY_RULES)];
        static EMPTY_LANG: HlLang = HlLang {
            def_class: "zero",
            kwmap: &[],
            disabled: &[],
            ends: &[],
            states: &EMPTY_STATES,
        };

        let mut states = HashMap::new();
        states.insert(
            -1,
            CompiledState {
                regex: OnceLock::from(Some(compile_pattern("(?:((a)))"))),
            },
        );
        let compiled = CompiledLang {
            states,
            ends: HashMap::new(),
            keywords: HashMap::new(),
            def_class: "code",
            kwmap: HashMap::new(),
            disabled: Vec::new(),
            tabsize: 4,
        };
        let tokens = tokenize(&compiled, &CONSUMED_LANG, "ab");
        assert_eq!(
            tokens
                .iter()
                .map(|token| (token.class, token.start, token.end))
                .collect::<Vec<_>>(),
            vec![("delim", 0, 1), ("inner", 1, 2)],
        );

        let mut states = HashMap::new();
        states.insert(
            -1,
            CompiledState {
                regex: OnceLock::from(Some(compile_pattern("(?:())"))),
            },
        );
        let compiled = CompiledLang {
            states,
            ends: HashMap::new(),
            keywords: HashMap::new(),
            def_class: "zero",
            kwmap: HashMap::new(),
            disabled: Vec::new(),
            tabsize: 4,
        };
        let tokens = tokenize(&compiled, &EMPTY_LANG, "a");
        assert_eq!(
            tokens
                .iter()
                .map(|token| (token.class, token.start, token.end))
                .collect::<Vec<_>>(),
            vec![("zero", 0, 1)],
        );
    }

    #[test]
    fn html_tag_fallback_scans_to_end() {
        assert!(find_html_tagname("x", 0).is_none());
        assert!(find_html_tagname("xy", 0).is_none());
        assert!(html_tag_re().is_match(b"x"));
    }

    #[test]
    fn dtd_tag_and_css_selector_cover_eof_and_colon_guard() {
        assert!(find_dtd_tagname("!x", 0).is_none());
        assert!(find_css_selector("a:hover", 0).is_some());
        assert!(find_css_selector("a: ", 0).is_none());
    }
}
