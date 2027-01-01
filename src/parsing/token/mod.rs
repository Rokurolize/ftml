/*
 * parsing/token/mod.rs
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

mod scanner;

pub(crate) use self::scanner::{
    is_url_terminal_backslash, scan_url_body_with_leading_host,
    wikidot_dash_split_bold_pair_end, wikidot_scan_url_body_past_bold_dash_tail,
    wikidot_scan_url_body_with_bracket_run, wikidot_trailing_format_pair,
    wikidot_url_terminal_follows,
};

#[cfg(test)]
mod lexer {
    // Since pest generates some code that clippy doesn't like
    #![allow(clippy::upper_case_acronyms, clippy::empty_docs)]

    use pest_derive::Parser;

    #[derive(Parser, Debug)]
    #[grammar = "parsing/lexer.pest"]
    pub struct TokenLexer;
}

#[cfg(test)]
use self::lexer::*;
use crate::utf16::Utf16IndexMap;
#[cfg(test)]
use pest::Parser;
#[cfg(test)]
use pest::iterators::{Pair, Pairs};
#[cfg(test)]
use std::fmt::Display;
use std::ops::Range;
use strum_macros::IntoStaticStr;

/// A token and its byte span in the source text.
///
/// Spans are stored as 32-bit byte positions. Tokenization panics if an
/// endpoint does not fit in `u32`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedToken {
    pub token: Token,
    span_start: [u8; 4],
    span_end: [u8; 4],
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct Utf16ExtractedToken<'a> {
    pub token: Token,
    pub slice: &'a str,
    pub span: Range<usize>,
}

impl ExtractedToken {
    /// Creates a token spanning `slice` at `span` in its source text.
    ///
    /// # Panics
    /// Panics if `span` does not match `slice`, or if either endpoint does not
    /// fit in `u32`.
    #[inline]
    #[track_caller]
    pub fn new(token: Token, slice: &str, span: Range<usize>) -> Self {
        assert_eq!(span.end.checked_sub(span.start), Some(slice.len()));
        ExtractedToken {
            token,
            span_start: u32::try_from(span.start)
                .expect("token span exceeds 4 GiB")
                .to_le_bytes(),
            span_end: u32::try_from(span.end)
                .expect("token span exceeds 4 GiB")
                .to_le_bytes(),
        }
    }

    #[inline]
    pub fn span_start(&self) -> usize {
        u32::from_le_bytes(self.span_start) as usize
    }

    #[inline]
    pub fn span_end(&self) -> usize {
        u32::from_le_bytes(self.span_end) as usize
    }

    #[inline]
    pub fn span(&self) -> Range<usize> {
        self.span_start()..self.span_end()
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.span_end() - self.span_start()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Returns this token's byte range sliced from the original source.
    ///
    /// # Panics
    /// Panics if the token did not come from `source`, or if its span is not
    /// valid UTF-8 in that source.
    #[inline]
    pub fn slice_in<'s>(&self, source: &'s str) -> &'s str {
        &source[self.span()]
    }

    #[cfg(test)]
    pub(crate) fn set_span(&mut self, span: Range<usize>) {
        assert_eq!(span.end.checked_sub(span.start), Some(self.len()));
        self.set_span_start(span.start);
        self.set_span_end(span.end);
    }

    pub(crate) fn shift_span(&mut self, offset: usize) {
        let length = self.len();
        let start = self
            .span_start()
            .checked_add(offset)
            .expect("token span exceeds 4 GiB");
        let end = start.checked_add(length).expect("token span exceeds 4 GiB");
        self.set_span_start(start);
        self.set_span_end(end);
    }

    fn set_span_start(&mut self, start: usize) {
        self.span_start = u32::try_from(start)
            .expect("token span exceeds 4 GiB")
            .to_le_bytes();
    }

    fn set_span_end(&mut self, end: usize) {
        self.span_end = u32::try_from(end)
            .expect("token span exceeds 4 GiB")
            .to_le_bytes();
    }

    #[must_use]
    pub fn to_utf16_indices<'a>(
        &self,
        source: &'a str,
        map: &Utf16IndexMap,
    ) -> Utf16ExtractedToken<'a> {
        let start = map.get_index(self.span_start());
        let end = map.get_index(self.span_end());

        Utf16ExtractedToken {
            token: self.token,
            slice: self.slice_in(source),
            span: start..end,
        }
    }
}

#[derive(
    Serialize, Deserialize, Enum, IntoStaticStr, Debug, Copy, Clone, PartialEq, Eq,
)]
#[serde(rename_all = "kebab-case")]
pub enum Token {
    LeftBracket,
    LeftBracketAnchor,
    LeftBracketStar,
    RightBracket,
    LeftBlock,
    LeftBlockEnd,
    LeftBlockAnchor,
    LeftBlockStar,
    LeftMath,
    LeftParentheses,
    RightBlock,
    RightMath,
    RightParentheses,
    DoubleDash,
    TripleDash,
    DoubleTilde,
    LeftDoubleAngle,
    ClearFloatBoth,
    ClearFloatLeft,
    ClearFloatRight,
    Pipe,
    Equals,
    Colon,
    Underscore,
    Quote,
    Heading,

    LineBreak,
    ParagraphBreak,
    Whitespace,

    Bold,
    Italics,
    Underline,
    Superscript,
    Subscript,
    LeftMonospace,
    RightMonospace,
    Color,
    Raw,
    LeftRaw,
    RightRaw,

    BulletItem,
    NumberedItem,

    LeftLink,
    LeftLinkStar,
    RightLink,

    TableColumn,
    TableColumnRight,
    TableColumnCenter,
    TableColumnTitle,

    Identifier,
    Email,
    Url,
    UrlStar,
    Variable,
    DoubleQuote,
    EscapedDoubleQuote,
    EscapedBackslash,
    DiscardedControl,
    RuntimeText,
    GeneratedPageLink,
    GeneratedTagLinks,

    LeftComment,
    InputStart,
    InputEnd,

    Other,
}

impl Token {
    #[cfg(test)]
    pub(crate) fn extract_all(text: &str) -> Vec<ExtractedToken> {
        debug!("Running lexer on input");

        scanner::extract_all(text)
    }

    pub(crate) fn extract_for_parse(
        text: &str,
        trailing_comment_closer: bool,
        cancellable: bool,
    ) -> Vec<ExtractedToken> {
        debug!("Running lexer on delayed authored input");

        scanner::extract_all_with_comment_scan_visits(
            text,
            trailing_comment_closer,
            cancellable,
        )
        .0
    }

    #[cfg(test)]
    fn extract_all_pest(text: &str) -> Vec<ExtractedToken> {
        let tokens = Self::extract_tokens_from_pairs(
            text,
            TokenLexer::parse(Rule::document, text),
        );
        let tokens = scanner::rewrite_pest_dash_runs(text, tokens);
        scanner::rewrite_pest_math_closers(text, tokens)
    }

    #[cfg(test)]
    fn extract_tokens_from_pairs<'a>(
        text: &'a str,
        result: Result<Pairs<'a, Rule>, impl Display>,
    ) -> Vec<ExtractedToken> {
        match result {
            Ok(pairs) => {
                debug!("Lexer produced pairs for processing");

                let token = Token::InputStart;
                let slice = "";
                let span = 0..0;
                let start = ExtractedToken::new(token, slice, span);

                let mut tokens = vec![start];
                tokens.extend(pairs.map(Token::convert_pair));
                tokens
            }
            Err(error) => lexer_error_tokens(text, error),
        }
    }

    #[cfg(test)]
    fn convert_pair(pair: Pair<Rule>) -> ExtractedToken {
        let rule = pair.as_rule();
        let slice = pair.as_str();
        let start = pair.as_span().start();
        let end = pair.as_span().end();
        let span = start..end;

        let token = Token::get_from_rule(rule);
        trace!("Converting pair '{:?}' into token {}", rule, token.name());

        ExtractedToken::new(token, slice, span)
    }

    #[cfg(test)]
    fn get_from_rule(rule: Rule) -> Token {
        match rule {
            Rule::left_comment => Token::LeftComment,
            Rule::left_bracket => Token::LeftBracket,
            Rule::left_bracket_anchor => Token::LeftBracketAnchor,
            Rule::left_bracket_star => Token::LeftBracketStar,
            Rule::right_bracket => Token::RightBracket,
            Rule::left_parens => Token::LeftParentheses,
            Rule::right_parens => Token::RightParentheses,
            Rule::left_block => Token::LeftBlock,
            Rule::left_block_end => Token::LeftBlockEnd,
            Rule::left_block_anchor => Token::LeftBlockAnchor,
            Rule::left_block_star => Token::LeftBlockStar,
            Rule::left_math => Token::LeftMath,
            Rule::right_block => Token::RightBlock,
            Rule::right_math => Token::RightMath,
            Rule::color => Token::Color,
            Rule::double_dash => Token::DoubleDash,
            Rule::triple_dash => Token::TripleDash,
            Rule::double_tilde => Token::DoubleTilde,
            Rule::left_double_angle => Token::LeftDoubleAngle,
            Rule::clear_float => Token::ClearFloatBoth,
            Rule::clear_float_left => Token::ClearFloatLeft,
            Rule::clear_float_right => Token::ClearFloatRight,
            Rule::pipe => Token::Pipe,
            Rule::colon => Token::Colon,
            Rule::underscore => Token::Underscore,
            Rule::equals => Token::Equals,
            Rule::quote => Token::Quote,
            Rule::heading => Token::Heading,

            Rule::line_break => Token::LineBreak,
            Rule::paragraph_break => Token::ParagraphBreak,
            Rule::space => Token::Whitespace,

            Rule::bold => Token::Bold,
            Rule::italics => Token::Italics,
            Rule::underline => Token::Underline,
            Rule::superscript => Token::Superscript,
            Rule::comma_run => Token::Other,
            Rule::subscript => Token::Subscript,
            Rule::left_monospace => Token::LeftMonospace,
            Rule::right_monospace => Token::RightMonospace,
            Rule::raw => Token::Raw,
            Rule::left_raw => Token::LeftRaw,
            Rule::right_raw => Token::RightRaw,

            Rule::bullet_item => Token::BulletItem,
            Rule::numbered_item => Token::NumberedItem,

            Rule::left_link => Token::LeftLink,
            Rule::left_link_star => Token::LeftLinkStar,
            Rule::right_link => Token::RightLink,
            Rule::dash_single => Token::Other,
            Rule::url_dash_close => Token::Url,
            Rule::url_star_dash_close => Token::UrlStar,
            Rule::email_dash_close => Token::Email,

            Rule::table_column => Token::TableColumn,
            Rule::table_column_right => Token::TableColumnRight,
            Rule::table_column_center => Token::TableColumnCenter,
            Rule::table_column_title => Token::TableColumnTitle,

            Rule::identifier => Token::Identifier,
            Rule::email => Token::Email,
            Rule::url => Token::Url,
            Rule::url_star => Token::UrlStar,
            Rule::url_star_pre => Token::Other,
            Rule::variable => Token::Variable,
            Rule::double_quote => Token::DoubleQuote,
            Rule::escaped_double_quote => Token::EscapedDoubleQuote,
            Rule::escaped_backslash => Token::EscapedBackslash,
            Rule::terminal_backslash => Token::LineBreak,
            Rule::discarded_control => Token::DiscardedControl,

            Rule::other => Token::Other,
            Rule::EOI => Token::InputEnd,

            Rule::document
            | Rule::token
            | Rule::comment
            | Rule::comment_interior
            | Rule::comment_close
            | Rule::url_char
            | Rule::url_body_char
            | Rule::url_bold_pair_body_byte
            | Rule::url_dash_split_tail
            | Rule::url_dash_split_bold_pair
            | Rule::url_terminal_byte
            | Rule::url_scan_delimiter
            | Rule::url_format_pair
            | Rule::url_pair_delimiter
            | Rule::url_pair_inner_byte
            | Rule::url_pair_post_byte
            | Rule::url_trailing_format_pair
            | Rule::url_trailing_del
            | Rule::leading_at_span
            | Rule::url_dash_body
            | Rule::leading_host_char
            | Rule::empty_host_delimiter
            | Rule::url_continuation_start
            | Rule::empty_host_without_continuation
            | Rule::raw_angle_close_ahead
            | Rule::ordinary_double_raw_closer_ahead
            | Rule::glued_angle_raw_overlap => {
                panic!("Received invalid pest rule: {rule:?}")
            }
        }
    }

    #[inline]
    pub fn name(self) -> &'static str {
        self.into()
    }
}

#[cfg(test)]
fn lexer_error_tokens(text: &str, error: impl Display) -> Vec<ExtractedToken> {
    error!("Error while lexing input in pest: {error}");
    let token = ExtractedToken::new(Token::Other, text, 0..text.len());
    vec![token]
}

#[cfg(test)]
mod test;
