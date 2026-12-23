/*
 * preproc/parser_functions/expression.rs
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

use std::cmp::Ordering;

use super::{WikidotParserFunctionOptions, WikidotZeroOperatorPolicy};

const MAX_EXPRESSION_BYTES: usize = 16 * 1024;
const MAX_OPERATIONS: usize = 512;
const MAX_PARENTHESES: usize = 128;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ExpressionError {
    Invalid,
    ResourceLimit,
    MissingOperand,
    EmptyParens,
    UnclosedParenthesis,
    UnexpectedRightParen,
    UndefinedConstant(String),
    UndefinedFunction(String),
    TooFewParameters(&'static str, usize, usize),
    TooFewArguments(String, usize, usize),
    TooManyArguments(String, usize, usize),
    MisplacedComma,
    TooManyValues,
    SyntaxNear(String),
    DivisionByZero,
    RemainderByZero,
}

impl ExpressionError {
    pub(super) fn runtime_message(&self) -> Option<String> {
        match self {
            Self::Invalid
            | Self::ResourceLimit
            | Self::MissingOperand
            | Self::EmptyParens => None,
            Self::UnclosedParenthesis => {
                Some("parser error: incorrect nesting of `(` and `)`".to_owned())
            }
            Self::UnexpectedRightParen => {
                Some("parser error: unexpected token `)`".to_owned())
            }
            Self::UndefinedConstant(name) => {
                Some(format!(r#"run-time error: undefined constant "{name}""#))
            }
            Self::UndefinedFunction(name) => {
                Some(format!(r#"run-time error: undefined function "{name}""#))
            }
            Self::TooFewParameters(operator, expected, actual) => Some(format!(
                r#"run-time error: too few parameters for operator "{operator}" ({expected} -> {actual})"#,
            )),
            Self::TooFewArguments(function, expected, actual) => Some(format!(
                r#"run-time error: too few arguments for function "{function}"({expected} -> {actual})"#,
            )),
            Self::TooManyArguments(function, expected, actual) => Some(format!(
                r#"run-time error: too many arguments for function "{function}"({expected} -> {actual})"#,
            )),
            Self::MisplacedComma => {
                Some("parser error: missing token `(` or misplaced token `,`".to_owned())
            }
            Self::TooManyValues => {
                Some("run-time error: too many values in the stack".to_owned())
            }
            Self::SyntaxNear(tail) => {
                // Live Wikidot uses PHP `substr($text, $i, 10)` (10 raw UTF-8
                // bytes, not 10 Unicode scalar values) and strips ``/``.
                let tail = format_syntax_near_tail(tail);
                Some(format!("syntax error near `{tail}`"))
            }
            Self::DivisionByZero => Some("run-time error: division by zero".to_owned()),
            Self::RemainderByZero => {
                Some("run-time error: rest-division by zero".to_owned())
            }
        }
    }

    pub(super) fn runtime_message_with_marker(
        &self,
        truncated_utf8_marker: char,
    ) -> Option<String> {
        match self {
            Self::SyntaxNear(tail) => {
                let tail =
                    format_syntax_near_tail_with_marker(tail, truncated_utf8_marker);
                Some(format!("syntax error near `{tail}`"))
            }
            _ => self.runtime_message(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Value {
    Number(f64),
    Boolean(bool),
    Null,
}

impl Value {
    fn number(self) -> f64 {
        match self {
            Self::Number(value) => value,
            Self::Boolean(value) => f64::from(value),
            Self::Null => 0.0,
        }
    }
}

pub(super) fn evaluate(
    expression: &str,
    options: WikidotParserFunctionOptions,
) -> Result<Value, ExpressionError> {
    if expression.len() > MAX_EXPRESSION_BYTES {
        return Err(ExpressionError::ResourceLimit);
    }
    if let Some(error_offset) = find_lexical_error_offset(expression) {
        return Err(ExpressionError::SyntaxNear(
            expression[error_offset..].to_owned(),
        ));
    }

    let mut parser = ExpressionParser {
        input: expression.as_bytes(),
        offset: 0,
        operations: 0,
        parentheses: 0,
        extra_stack_values: 0,
        value_stack: Vec::new(),
        options,
    };
    let result = match parser.parse_or() {
        Ok(value) => value,
        Err(ExpressionError::EmptyParens) if parser.at_eof() => Value::Null,
        Err(ExpressionError::EmptyParens) => {
            return Err(ExpressionError::Invalid);
        }
        Err(ExpressionError::MissingOperand) => {
            parser.skip_space();
            if let Some(operator) = parser.peek_binary_operator() {
                parser.offset += operator.len();
                parser.skip_space();
                if parser.offset == parser.input.len()
                    || parser.peek_binary_operator().is_some()
                {
                    return Err(ExpressionError::TooFewParameters(operator, 2, 0));
                }
                return match parser.parse_or() {
                    Ok(_) => Err(ExpressionError::TooFewParameters(operator, 2, 1)),
                    Err(
                        ExpressionError::MissingOperand | ExpressionError::EmptyParens,
                    ) => Err(ExpressionError::TooFewParameters(operator, 2, 0)),
                    Err(ExpressionError::Invalid) => {
                        Err(invalid_expression_error(expression, parser.offset))
                    }
                    Err(error) => Err(error),
                };
            }
            let tail = syntax_tail(expression, parser.offset);
            if tail.is_empty() {
                return Err(ExpressionError::Invalid);
            }
            if tail.starts_with(',') && is_safe_error_tail(&tail) {
                return Err(ExpressionError::MisplacedComma);
            }
            return Err(ExpressionError::SyntaxNear(tail));
        }
        Err(ExpressionError::Invalid) => {
            return Err(invalid_expression_error(expression, parser.offset));
        }
        Err(error) => return Err(error),
    };
    parser.skip_space();
    if parser.offset != parser.input.len() {
        loop {
            parser.skip_space();
            if parser.offset == parser.input.len() {
                return Err(ExpressionError::TooManyValues);
            }
            let tail = syntax_tail(expression, parser.offset);
            let tail_ref = tail.as_str();
            if tail_ref.starts_with(')') {
                return Err(ExpressionError::UnexpectedRightParen);
            }
            if tail_ref.starts_with(',') && is_safe_error_tail(tail_ref) {
                return Err(ExpressionError::MisplacedComma);
            }
            if leading_number(tail_ref) || leading_identifier(tail_ref).is_some() {
                let _ = parser.parse_or()?;
                continue;
            }
            return Err(ExpressionError::SyntaxNear(tail));
        }
    }
    if parser.extra_stack_values > 0 {
        return Err(ExpressionError::TooManyValues);
    }
    Ok(result)
}

pub(crate) const WIKIDOT_TRUNCATED_UTF8_SENTINEL: char = '\u{fdd5}';

pub(super) fn format_syntax_near_tail(tail: &str) -> String {
    format_syntax_near_tail_with_marker(tail, '\u{fffd}')
}

pub(super) fn format_syntax_near_tail_with_marker(
    tail: &str,
    truncated_utf8_marker: char,
) -> String {
    let bytes = tail.as_bytes();
    let limit = bytes.len().min(10);
    let mut valid_end = limit;
    while valid_end > 0 && !tail.is_char_boundary(valid_end) {
        valid_end -= 1;
    }
    let mut out: String = tail[..valid_end]
        .chars()
        .filter(|character| !matches!(character, '\x0b' | '\x0c'))
        .collect();
    if valid_end < limit {
        out.push(truncated_utf8_marker);
    }
    out
}

fn find_lexical_error_offset(expression: &str) -> Option<usize> {
    let bytes = expression.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b' ' || b == b'\t' {
            i += 1;
            continue;
        }
        if b.is_ascii_digit()
            || (b == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
        {
            if b.is_ascii_digit() {
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                if bytes.get(i) == Some(&b'.') {
                    i += 1;
                    while i < bytes.len() && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            } else {
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
            }
            continue;
        }
        if i + 1 < bytes.len() {
            let two = &bytes[i..i + 2];
            if matches!(two, b"&&" | b"||" | b"==" | b"!=" | b"<=" | b">=") {
                i += 2;
                continue;
            }
        }
        if b"+-*/%^<>!(),".contains(&b) {
            i += 1;
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_')
            {
                i += 1;
            }
            continue;
        }
        return Some(i);
    }
    None
}

fn syntax_tail(expression: &str, offset: usize) -> String {
    expression[offset..]
        .chars()
        .filter(|character| !character.is_control())
        .collect()
}

fn leading_identifier(tail: &str) -> Option<&str> {
    let tail = tail.trim_start_matches(|character: char| character.is_ascii_whitespace());
    if !tail
        .as_bytes()
        .first()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_')
    {
        return None;
    }
    let end = tail
        .bytes()
        .position(|byte| !(byte.is_ascii_alphanumeric() || byte == b'_'))
        .unwrap_or(tail.len());
    Some(&tail[..end])
}

fn leading_number(tail: &str) -> bool {
    let tail = tail.trim_start_matches(|character: char| character.is_ascii_whitespace());
    let bytes = tail.as_bytes();
    bytes.first().is_some_and(u8::is_ascii_digit)
        || (bytes.first() == Some(&b'.') && bytes.get(1).is_some_and(u8::is_ascii_digit))
}

fn is_safe_error_tail(tail: &str) -> bool {
    !tail.is_empty()
        && tail.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || byte.is_ascii_whitespace()
                || b"_|+-*/%<>=!().,".contains(&byte)
        })
}

#[derive(Debug)]
struct ExpressionParser<'a> {
    input: &'a [u8],
    offset: usize,
    operations: usize,
    parentheses: usize,
    extra_stack_values: usize,
    value_stack: Vec<Value>,
    options: WikidotParserFunctionOptions,
}

impl ExpressionParser<'_> {
    fn parse_or(&mut self) -> Result<Value, ExpressionError> {
        let mut value = self.parse_and()?;
        while self.consume("||") {
            self.operation()?;
            self.value_stack.push(value);
            let right = self.operator_rhs("||", Self::parse_and)?;
            let Some(left) = self.value_stack.pop() else {
                return Err(ExpressionError::TooFewParameters("||", 2, 1));
            };
            value = Value::Boolean(truthy(left) || truthy(right));
        }
        Ok(value)
    }

    fn parse_and(&mut self) -> Result<Value, ExpressionError> {
        let mut value = self.parse_comparison()?;
        while self.consume("&&") {
            self.operation()?;
            self.value_stack.push(value);
            let right = self.operator_rhs("&&", Self::parse_comparison)?;
            let Some(left) = self.value_stack.pop() else {
                return Err(ExpressionError::TooFewParameters("&&", 2, 1));
            };
            value = Value::Boolean(truthy(left) && truthy(right));
        }
        Ok(value)
    }

    fn parse_comparison(&mut self) -> Result<Value, ExpressionError> {
        let mut left = self.parse_additive()?;
        while let Some(operator) = [">=", "<=", "==", "!=", ">", "<"]
            .into_iter()
            .find(|operator| self.consume(operator))
        {
            self.operation()?;
            self.value_stack.push(left);
            let right = self.operator_rhs(operator, Self::parse_additive)?;
            let Some(lhs) = self.value_stack.pop() else {
                return Err(ExpressionError::TooFewParameters(operator, 2, 1));
            };
            left = Value::Boolean(compare_values(operator, lhs, right));
        }
        Ok(left)
    }

    fn parse_additive(&mut self) -> Result<Value, ExpressionError> {
        let mut value = self.parse_multiplicative()?;
        loop {
            if self.consume("+") {
                self.operation()?;
                self.value_stack.push(value);
                let right = self.operator_rhs("+", Self::parse_multiplicative)?;
                let Some(left) = self.value_stack.pop() else {
                    return Err(ExpressionError::TooFewParameters("+", 2, 1));
                };
                value = Value::Number(left.number() + right.number());
            } else if self.consume("-") {
                self.operation()?;
                self.value_stack.push(value);
                let right = self.operator_rhs("-", Self::parse_multiplicative)?;
                let Some(left) = self.value_stack.pop() else {
                    return Err(ExpressionError::TooFewParameters("-", 2, 1));
                };
                value = Value::Number(left.number() - right.number());
            } else {
                return Ok(value);
            }
        }
    }

    fn parse_multiplicative(&mut self) -> Result<Value, ExpressionError> {
        let mut value = self.parse_power()?;
        loop {
            let prev_is_rparen = self.offset > 0 && self.input[self.offset - 1] == b')';
            if self.consume("*") {
                self.operation()?;
                self.value_stack.push(value);
                let right = self.operator_rhs("*", Self::parse_power)?;
                let Some(left) = self.value_stack.pop() else {
                    return Err(ExpressionError::TooFewParameters("*", 2, 1));
                };
                value = Value::Number(left.number() * right.number());
            } else if self.consume("/") {
                self.operation()?;
                self.value_stack.push(value);
                let right = self.operator_rhs("/", Self::parse_power)?;
                let Some(left) = self.value_stack.pop() else {
                    return Err(ExpressionError::TooFewParameters("/", 2, 1));
                };
                if matches!(right, Value::Null | Value::Boolean(false)) {
                    value = Value::Boolean(false);
                } else {
                    let divisor = right.number();
                    if divisor == 0.0 {
                        match self.options.zero_operator_policy {
                            WikidotZeroOperatorPolicy::RuntimeError => {
                                return Err(ExpressionError::DivisionByZero);
                            }
                            WikidotZeroOperatorPolicy::ReplaceOperationWithZero => {
                                value = Value::Number(0.0);
                            }
                        }
                    } else {
                        value = Value::Number(left.number() / divisor);
                    }
                }
            } else if self.consume("%") {
                self.operation()?;
                self.value_stack.push(value);
                let right = self.operator_rhs("%", Self::parse_power)?;
                let Some(left) = self.value_stack.pop() else {
                    return Err(ExpressionError::TooFewParameters("%", 2, 1));
                };
                if matches!(right, Value::Null | Value::Boolean(false)) {
                    value = Value::Boolean(false);
                } else {
                    let raw_divisor = right.number();
                    if raw_divisor == 0.0 {
                        match self.options.zero_operator_policy {
                            WikidotZeroOperatorPolicy::RuntimeError => {
                                return Err(ExpressionError::RemainderByZero);
                            }
                            WikidotZeroOperatorPolicy::ReplaceOperationWithZero => {
                                value = Value::Number(0.0);
                            }
                        }
                    } else {
                        let divisor = raw_divisor.trunc();
                        if divisor == 0.0 {
                            value = Value::Boolean(false);
                        } else {
                            value = Value::Number(left.number().trunc() % divisor);
                        }
                    }
                }
            } else if self.starts_implicit_multiplication(prev_is_rparen) {
                self.operation()?;
                self.value_stack.push(value);
                let right = self.operator_rhs("*", Self::parse_power)?;
                let Some(left) = self.value_stack.pop() else {
                    return Err(ExpressionError::TooFewParameters("*", 2, 1));
                };
                value = Value::Number(left.number() * right.number());
            } else {
                return Ok(value);
            }
        }
    }

    fn parse_power(&mut self) -> Result<Value, ExpressionError> {
        let left = self.parse_unary()?;
        if !self.consume("^") {
            return Ok(left);
        }
        self.operation()?;
        self.value_stack.push(left);
        let right = self.operator_rhs("^", Self::parse_power)?;
        let Some(left) = self.value_stack.pop() else {
            return Err(ExpressionError::TooFewParameters("^", 2, 1));
        };
        Ok(Value::Number(left.number().powf(right.number())))
    }

    fn parse_unary(&mut self) -> Result<Value, ExpressionError> {
        if self.consume("+") {
            self.operation()?;
            match self.unary_operand("+")? {
                Value::Null => Ok(Value::Null),
                operand => Ok(Value::Number(0.0 + operand.number())),
            }
        } else if self.consume("-") {
            self.operation()?;
            match self.unary_operand("-")? {
                Value::Null => Ok(Value::Null),
                operand => Ok(Value::Number(0.0 - operand.number())),
            }
        } else if self.consume("!") {
            self.operation()?;
            match self.unary_operand("!")? {
                Value::Null => Ok(Value::Null),
                operand => Ok(Value::Number(f64::from(!truthy(operand)))),
            }
        } else {
            self.parse_primary()
        }
    }

    fn parse_primary(&mut self) -> Result<Value, ExpressionError> {
        if self.consume("(") {
            self.parentheses += 1;
            if self.parentheses > MAX_PARENTHESES {
                return Err(ExpressionError::ResourceLimit);
            }
            if self.consume(")") {
                self.parentheses -= 1;
                return Err(ExpressionError::EmptyParens);
            }
            if self.at_eof() {
                return Err(ExpressionError::UnclosedParenthesis);
            }
            let mut value = match self.parse_or() {
                Ok(value) => value,
                Err(ExpressionError::EmptyParens) if self.consume(")") => {
                    self.parentheses -= 1;
                    return Err(ExpressionError::EmptyParens);
                }
                Err(ExpressionError::MissingOperand) if self.at_eof() => {
                    return Err(ExpressionError::UnclosedParenthesis);
                }
                Err(error) => return Err(error),
            };
            while self.consume(",") {
                if self.at_eof() {
                    return Err(ExpressionError::UnclosedParenthesis);
                }
                value = match self.parse_or() {
                    Ok(next) => {
                        self.extra_stack_values += 1;
                        next
                    }
                    Err(ExpressionError::MissingOperand) if self.at_eof() => {
                        return Err(ExpressionError::UnclosedParenthesis);
                    }
                    Err(error) => return Err(error),
                };
            }
            if !self.consume(")") {
                return Err(self.unclosed_paren_error());
            }
            self.parentheses -= 1;
            return Ok(value);
        }

        self.skip_space();
        let Some(&byte) = self.input.get(self.offset) else {
            return Err(ExpressionError::MissingOperand);
        };
        if byte == b')' {
            if self.parentheses == 0 {
                return Err(ExpressionError::UnexpectedRightParen);
            }
            return Err(ExpressionError::MissingOperand);
        }
        if byte == b',' {
            return Err(ExpressionError::MissingOperand);
        }
        if byte.is_ascii_alphabetic() || byte == b'_' {
            return self.parse_function();
        }
        if byte.is_ascii_digit()
            || (byte == b'.'
                && self
                    .input
                    .get(self.offset + 1)
                    .is_some_and(u8::is_ascii_digit))
        {
            return self.parse_number();
        }
        if byte == b'.' {
            if self.offset + 1 == self.input.len() {
                return Err(ExpressionError::SyntaxNear(".".to_owned()));
            }
            return Err(ExpressionError::Invalid);
        }
        if self.peek_binary_operator().is_some() {
            return Err(ExpressionError::MissingOperand);
        }
        Err(ExpressionError::SyntaxNear(syntax_tail(
            self.remaining(),
            0,
        )))
    }

    fn parse_function(&mut self) -> Result<Value, ExpressionError> {
        self.skip_space();
        let start = self.offset;
        while self
            .input
            .get(self.offset)
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        {
            self.offset += 1;
        }
        let name = &self.input[start..self.offset];
        if name == b"true" {
            return Ok(Value::Boolean(true));
        }
        if name == b"false" {
            return Ok(Value::Boolean(false));
        }
        if name.eq_ignore_ascii_case(b"null") {
            return Ok(Value::Null);
        }
        if !self.consume("(") {
            if name == b"PI" {
                return Ok(Value::Number(std::f64::consts::PI));
            }
            return Err(ExpressionError::UndefinedConstant(
                String::from_utf8_lossy(name).into_owned(),
            ));
        }

        self.parentheses += 1;
        if self.parentheses > MAX_PARENTHESES {
            return Err(ExpressionError::ResourceLimit);
        }
        let mut argc = 0usize;
        if !self.consume(")") {
            if self.at_eof() {
                return Err(ExpressionError::UnclosedParenthesis);
            }
            if let Some(arg) = self.parse_function_arg()? {
                self.value_stack.push(arg);
            }
            argc += 1;
            while self.consume(",") {
                if self.at_eof() {
                    return Err(ExpressionError::UnclosedParenthesis);
                }
                if let Some(arg) = self.parse_function_arg()? {
                    self.value_stack.push(arg);
                }
                argc += 1;
            }
            if !self.consume(")") {
                return Err(self.unclosed_paren_error());
            }
        }
        self.parentheses -= 1;
        self.operation()?;

        let name_string = String::from_utf8_lossy(name).into_owned();
        match name {
            b"abs" if argc == 0 => {
                Err(ExpressionError::TooFewArguments(name_string, 1, argc))
            }
            b"abs" if argc > 1 => {
                Err(ExpressionError::TooManyArguments(name_string, 1, argc))
            }
            b"min" | b"max" if argc < 2 => {
                Err(ExpressionError::TooFewArguments(name_string, 2, argc))
            }
            b"abs" => {
                let arguments = self.pop_function_args(argc);
                Ok(Value::Number(arguments[0].number().abs()))
            }
            b"min" => {
                let arguments = self.pop_function_args(argc);
                Ok(Value::Number(loose_extremum(arguments, true)))
            }
            b"max" => {
                let arguments = self.pop_function_args(argc);
                Ok(Value::Number(loose_extremum(arguments, false)))
            }
            _ => Err(ExpressionError::UndefinedFunction(name_string)),
        }
    }

    fn pop_function_args(&mut self, argc: usize) -> Vec<Value> {
        let mut arguments = Vec::with_capacity(argc);
        for _ in 0..argc {
            arguments.push(self.value_stack.pop().unwrap_or(Value::Null));
        }
        arguments.reverse();
        arguments
    }

    fn parse_number(&mut self) -> Result<Value, ExpressionError> {
        self.skip_space();
        let start = self.offset;
        let mut decimal = false;
        while let Some(byte) = self.input.get(self.offset) {
            if byte.is_ascii_digit() {
                self.offset += 1;
            } else if *byte == b'.' && !decimal {
                decimal = true;
                self.offset += 1;
            } else {
                break;
            }
        }
        if start == self.offset || self.input[start..self.offset] == *b"." {
            return Err(ExpressionError::Invalid);
        }
        std::str::from_utf8(&self.input[start..self.offset])
            .ok()
            .and_then(|value| value.parse::<f64>().ok())
            .map(Value::Number)
            .ok_or(ExpressionError::Invalid)
    }

    fn consume(&mut self, expected: &str) -> bool {
        self.skip_space();
        if self.input[self.offset..].starts_with(expected.as_bytes()) {
            self.offset += expected.len();
            true
        } else {
            false
        }
    }

    fn skip_space(&mut self) {
        while self
            .input
            .get(self.offset)
            .is_some_and(u8::is_ascii_whitespace)
        {
            self.offset += 1;
        }
    }

    fn operator_rhs(
        &mut self,
        operator: &'static str,
        parse: fn(&mut Self) -> Result<Value, ExpressionError>,
    ) -> Result<Value, ExpressionError> {
        match parse(self) {
            Ok(value) => Ok(value),
            Err(ExpressionError::MissingOperand | ExpressionError::EmptyParens) => {
                Err(ExpressionError::TooFewParameters(operator, 2, 1))
            }
            Err(error) => Err(error),
        }
    }

    fn unary_operand(
        &mut self,
        operator: &'static str,
    ) -> Result<Value, ExpressionError> {
        match self.parse_unary() {
            Ok(value) => Ok(value),
            Err(ExpressionError::MissingOperand | ExpressionError::EmptyParens) => {
                Err(ExpressionError::TooFewParameters(operator, 1, 0))
            }
            Err(error) => Err(error),
        }
    }

    fn parse_function_arg(&mut self) -> Result<Option<Value>, ExpressionError> {
        self.skip_space();
        if matches!(self.input.get(self.offset), Some(b')' | b',')) {
            return Ok(None);
        }
        match self.parse_or() {
            Ok(value) => Ok(Some(value)),
            Err(ExpressionError::MissingOperand) if self.at_eof() => {
                Err(ExpressionError::UnclosedParenthesis)
            }
            Err(error) => Err(error),
        }
    }

    fn unclosed_paren_error(&mut self) -> ExpressionError {
        self.skip_space();
        if self.offset < self.input.len() && !self.starts_valid_token() {
            return ExpressionError::SyntaxNear(syntax_tail(self.remaining(), 0));
        }
        ExpressionError::UnclosedParenthesis
    }

    fn starts_implicit_multiplication(&mut self, prev_is_rparen: bool) -> bool {
        self.skip_space();
        let Some(&byte) = self.input.get(self.offset) else {
            return false;
        };
        if byte == b'(' {
            return true;
        }
        prev_is_rparen
            && (byte.is_ascii_digit()
                || (byte == b'.'
                    && self
                        .input
                        .get(self.offset + 1)
                        .is_some_and(u8::is_ascii_digit)))
    }

    fn starts_valid_token(&self) -> bool {
        let Some(&byte) = self.input.get(self.offset) else {
            return true;
        };
        byte.is_ascii_alphanumeric()
            || matches!(byte, b'_' | b'.' | b'(' | b')' | b',' | b'+' | b'-' | b'!')
            || self.peek_binary_operator().is_some()
    }

    fn peek_binary_operator(&self) -> Option<&'static str> {
        let rest = &self.input[self.offset..];
        [
            "||", "&&", ">=", "<=", "==", "!=", ">", "<", "*", "/", "%", "^",
        ]
        .into_iter()
        .find(|operator| rest.starts_with(operator.as_bytes()))
    }

    fn at_eof(&mut self) -> bool {
        self.skip_space();
        self.offset == self.input.len()
    }

    fn remaining(&self) -> &str {
        std::str::from_utf8(&self.input[self.offset..]).unwrap_or_default()
    }

    fn operation(&mut self) -> Result<(), ExpressionError> {
        self.operations += 1;
        if self.operations > MAX_OPERATIONS {
            Err(ExpressionError::ResourceLimit)
        } else {
            Ok(())
        }
    }
}

pub(super) fn truthy(value: Value) -> bool {
    match value {
        Value::Number(value) => value != 0.0,
        Value::Boolean(value) => value,
        Value::Null => false,
    }
}

fn loose_extremum(arguments: Vec<Value>, minimum: bool) -> f64 {
    let mut arguments = arguments.into_iter();
    let mut result = arguments.next().expect("minimum arity checked");
    for next in arguments {
        let ordering = loose_ordering(next, result);
        let replace = if minimum {
            ordering == Ordering::Less
        } else {
            ordering == Ordering::Greater
        };
        if replace {
            result = next;
        }
    }
    result.number()
}

fn loose_ordering(left: Value, right: Value) -> Ordering {
    if matches!(left, Value::Boolean(_) | Value::Null)
        || matches!(right, Value::Boolean(_) | Value::Null)
    {
        return u8::from(truthy(left)).cmp(&u8::from(truthy(right)));
    }
    left.number()
        .partial_cmp(&right.number())
        .unwrap_or(Ordering::Equal)
}

fn compare_values(operator: &str, left: Value, right: Value) -> bool {
    if matches!(left, Value::Boolean(_) | Value::Null)
        || matches!(right, Value::Boolean(_) | Value::Null)
    {
        let left = u8::from(truthy(left));
        let right = u8::from(truthy(right));
        return match operator {
            ">=" => left >= right,
            "<=" => left <= right,
            "==" => left == right,
            "!=" => left != right,
            ">" => left > right,
            "<" => left < right,
            _ => unreachable!("comparison operator comes from fixed list"),
        };
    }
    let left = left.number();
    let right = right.number();
    match operator {
        ">=" => left >= right,
        "<=" => left <= right,
        "==" => left == right,
        "!=" => left != right,
        ">" => left > right,
        "<" => left < right,
        _ => unreachable!("comparison operator comes from fixed list"),
    }
}

pub(super) fn format_value(value: Value) -> String {
    match value {
        Value::Boolean(value) => value.to_string(),
        Value::Null => String::new(),
        Value::Number(value) => format_number(value),
    }
}

fn format_number(value: f64) -> String {
    if value.is_nan() {
        return "NAN".to_owned();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-INF".to_owned()
        } else {
            "INF".to_owned()
        };
    }
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0".to_owned()
        } else {
            "0".to_owned()
        };
    }
    let scientific = format!("{value:.11E}");
    let (mantissa, raw_exponent) = scientific
        .split_once('E')
        .expect("scientific notation contains E");
    let exponent: i32 = raw_exponent.parse().expect("f64 exponent fits in i32");
    if !(-4..12).contains(&exponent) {
        let mut mantissa = mantissa.trim_end_matches('0').to_owned();
        if mantissa.ends_with('.') {
            mantissa.push('0');
        }
        let sign = if exponent < 0 { '-' } else { '+' };
        return format!("{mantissa}E{sign}{}", exponent.abs());
    }
    let decimals = (11 - exponent) as usize;
    let mut output = format!("{value:.decimals$}");
    if output.contains('.') {
        while output.ends_with('0') {
            output.pop();
        }
        if output.ends_with('.') {
            output.pop();
        }
    }
    output
}

fn invalid_expression_error(expression: &str, offset: usize) -> ExpressionError {
    let tail = syntax_tail(expression, offset);
    if tail.is_empty() {
        unreachable!("invalid expression error always has a non-empty syntax tail");
    }
    ExpressionError::SyntaxNear(tail)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(value: f64) -> Result<Value, ExpressionError> {
        Ok(Value::Number(value))
    }

    #[test]
    fn evaluates_precedence_functions_and_boolean_operators() {
        let options = WikidotParserFunctionOptions::default();
        assert_eq!(evaluate("2*(2-1)", options), number(2.0));
        assert_eq!(evaluate("abs(-100)", options), number(100.0));
        assert_eq!(evaluate("min(4,1,-4,6,-10)", options), number(-10.0));
        assert_eq!(evaluate("min(1,)", options), number(0.0));
        assert_eq!(evaluate("min(1, )", options), number(0.0));
        assert_eq!(evaluate("max(-5,)", options), number(-5.0));
        assert_eq!(evaluate("max(4,1,-4,6,-10)", options), number(6.0));
        assert_eq!(
            evaluate("0 || (1 && !0)", options),
            Ok(Value::Boolean(true))
        );
        assert_eq!(evaluate("1 || 0", options), Ok(Value::Boolean(true)));
        assert_eq!(evaluate("0 && 1", options), Ok(Value::Boolean(false)));
    }

    #[test]
    fn evaluates_chained_comparisons_left_to_right_with_boolean_coercion() {
        let options = WikidotParserFunctionOptions::default();
        for (expression, expected) in [
            ("1==2<3", true),
            ("1<2==1", true),
            ("1<2<3", false),
            ("3>2>1", false),
            ("3>2>0", true),
            ("1==2==0", true),
            ("1==2==false", true),
            ("1==1==1", true),
            ("1!=2!=1", false),
            ("1!=2!=0", true),
            ("1==2<-1", true),
            ("1==1==-1", true),
        ] {
            assert_eq!(
                evaluate(expression, options),
                Ok(Value::Boolean(expected)),
                "{expression}",
            );
        }
    }

    #[test]
    fn min_max_select_by_loose_comparison_for_bool_and_null_arguments() {
        let options = WikidotParserFunctionOptions::default();
        assert_eq!(evaluate("min(null, -1)", options), number(0.0));
        assert_eq!(evaluate("max(false, -1)", options), number(-1.0));
        assert_eq!(evaluate("min(false, -1)", options), number(0.0));
        assert_eq!(evaluate("max(null, -1)", options), number(-1.0));
        assert_eq!(evaluate("null", options), Ok(Value::Null));
        assert_eq!(format_value(Value::Null), "");
        assert_eq!(evaluate("min(1,)", options), number(0.0));
        assert_eq!(evaluate("max(-5,)", options), number(-5.0));
        assert_eq!(evaluate("min(-1, true)", options), number(-1.0));
        assert_eq!(evaluate("min(true, -1)", options), number(1.0));
        assert_eq!(evaluate("min(2, true)", options), number(2.0));
        assert_eq!(evaluate("min(true, 2)", options), number(1.0));
        assert_eq!(evaluate("min(true, 5)", options), number(1.0));
        assert_eq!(evaluate("min(5, true)", options), number(5.0));
        assert_eq!(evaluate("max(-1, true)", options), number(-1.0));
        assert_eq!(evaluate("max(true, -1)", options), number(1.0));
        assert_eq!(evaluate("max(2, true)", options), number(2.0));
        assert_eq!(evaluate("max(true, 2)", options), number(1.0));
    }

    #[test]
    fn null_loose_comparison_matches_php_boolean_coercion() {
        let options = WikidotParserFunctionOptions::default();
        for (expression, expected) in [
            ("null < -1", true),
            ("null > -1", false),
            ("null <= -1", true),
            ("null >= -1", false),
            ("-1 < null", false),
            ("-1 > null", true),
            ("-1 <= null", false),
            ("-1 >= null", true),
            ("NULL < -1", true),
            ("NULL > -1", false),
            ("null == 0", true),
            ("null != 0", false),
            ("null < 0", false),
            ("null > 0", false),
            ("null <= 0", true),
            ("null >= 0", true),
            ("null < 1", true),
            ("null > 1", false),
            ("null == -1", false),
            ("null != -1", true),
            ("null < (-1)^0.5", true),
            ("(-1)^0.5 > null", true),
            ("null <= (-1)^0.5", true),
            ("(-1)^0.5 >= null", true),
        ] {
            assert_eq!(
                evaluate(expression, options),
                Ok(Value::Boolean(expected)),
                "{expression}",
            );
        }
    }

    #[test]
    fn evaluates_ordinary_operator_and_literal_boundaries() {
        let options = WikidotParserFunctionOptions::default();

        for (expression, expected) in [
            ("1<2", Value::Boolean(true)),
            ("8/2", Value::Number(4.0)),
            ("5%2", Value::Number(1.0)),
            ("+2", Value::Number(2.0)),
            ("true + false", Value::Number(1.0)),
            ("1.5 + .5", Value::Number(2.0)),
        ] {
            assert_eq!(evaluate(expression, options), Ok(expected), "{expression}");
        }
        assert_eq!(format_value(Value::Number(0.0)), "0");
        assert_eq!(format_value(Value::Number(1e20)), "1.0E+20");
        assert_eq!(format_value(Value::Number(-1e20)), "-1.0E+20");
        assert_eq!(format_value(Value::Number(1.25e20)), "1.25E+20");
        assert_eq!(format_value(Value::Number(1e-12)), "1.0E-12");
        assert_eq!(format_value(Value::Number(1.5e-12)), "1.5E-12");
        assert_eq!(format_value(Value::Number(2f64.sqrt())), "1.41421356237");
        assert_eq!(format_value(Value::Number(100.0 / 7.0)), "14.2857142857");
        assert_eq!(format_value(Value::Number(1e-5)), "1.0E-5");
        assert_eq!(
            format_value(Value::Number(0.000123456789012345)),
            "0.000123456789012"
        );
        assert_eq!(format_value(Value::Number(999.999999999999)), "1000");
        assert_eq!(
            format_value(Value::Number(1234567890123.45)),
            "1.23456789012E+12"
        );
    }

    #[test]
    fn rejects_malformed_depth_and_operation_boundaries() {
        let options = WikidotParserFunctionOptions::default();
        let deep_parentheses = format!(
            "{}1{}",
            "(".repeat(MAX_PARENTHESES + 1),
            ")".repeat(MAX_PARENTHESES + 1),
        );
        let deep_functions = format!(
            "{}1{}",
            "abs(".repeat(MAX_PARENTHESES + 1),
            ")".repeat(MAX_PARENTHESES + 1),
        );

        assert_eq!(
            evaluate("1 2", options),
            Err(ExpressionError::TooManyValues),
        );
        for expression in ["(1", "abs(1"] {
            assert_eq!(
                evaluate(expression, options),
                Err(ExpressionError::UnclosedParenthesis),
                "{expression}",
            );
        }
        assert_eq!(
            evaluate(".", options),
            Err(ExpressionError::SyntaxNear(".".to_owned())),
        );
        for expression in [deep_parentheses.as_str(), deep_functions.as_str()] {
            assert_eq!(
                evaluate(expression, options),
                Err(ExpressionError::ResourceLimit),
                "{expression}",
            );
            assert_eq!(
                evaluate(expression, options).unwrap_err().runtime_message(),
                None,
                "{expression}",
            );
        }

        let mut parser = ExpressionParser {
            input: b"",
            offset: 0,
            operations: MAX_OPERATIONS,
            parentheses: 0,
            extra_stack_values: 0,
            value_stack: Vec::new(),
            options,
        };
        assert_eq!(parser.operation(), Err(ExpressionError::ResourceLimit));
    }

    #[test]
    fn wikidot_error_fidelity_for_unknown_functions_and_extra_values() {
        let options = WikidotParserFunctionOptions::default();
        assert_eq!(
            evaluate("unknown_func(1)", options),
            Err(ExpressionError::UndefinedFunction(
                "unknown_func".to_owned()
            )),
        );
        assert_eq!(
            evaluate("unknown_func(1)", options)
                .unwrap_err()
                .runtime_message(),
            Some(r#"run-time error: undefined function "unknown_func""#.to_owned()),
        );
        assert_eq!(
            evaluate("abc_def", options),
            Err(ExpressionError::UndefinedConstant("abc_def".to_owned())),
        );
        assert_eq!(
            evaluate("1..2", options),
            Err(ExpressionError::TooManyValues),
        );
        assert_eq!(
            evaluate("1..2", options).unwrap_err().runtime_message(),
            Some("run-time error: too many values in the stack".to_owned()),
        );
    }

    #[test]
    fn distinguishes_zero_operator_errors() {
        let options = WikidotParserFunctionOptions::default();
        assert_eq!(
            evaluate("1/0+1", options),
            Err(ExpressionError::DivisionByZero),
        );
        assert_eq!(
            evaluate("1%0", options),
            Err(ExpressionError::RemainderByZero),
        );
    }

    #[test]
    fn optional_zero_policy_replaces_only_the_zero_operator_result() {
        let options = WikidotParserFunctionOptions {
            zero_operator_policy: WikidotZeroOperatorPolicy::ReplaceOperationWithZero,
        };
        assert_eq!(evaluate("1/0+1", options), number(1.0));
        assert_eq!(evaluate("5%0+2", options), number(2.0));
    }

    #[test]
    fn invalid_and_bounded_expressions_are_distinct_from_runtime_errors() {
        let options = WikidotParserFunctionOptions::default();
        assert_eq!(
            evaluate("abs(1,2)", options),
            Err(ExpressionError::TooManyArguments("abs".to_owned(), 1, 2)),
        );
        assert_eq!(
            evaluate("missing", options),
            Err(ExpressionError::UndefinedConstant("missing".to_owned())),
        );
        assert_eq!(
            evaluate("1 +", options),
            Err(ExpressionError::TooFewParameters("+", 2, 1)),
        );
        assert_eq!(
            evaluate("1,2", options),
            Err(ExpressionError::MisplacedComma),
        );
        assert_eq!(
            evaluate("1|YES|NO", options),
            Err(ExpressionError::SyntaxNear("|YES|NO".to_owned())),
        );
        assert_eq!(
            evaluate("unknown(1)", options),
            Err(ExpressionError::UndefinedFunction("unknown".to_owned())),
        );
        assert_eq!(
            evaluate(&"1+".repeat(129), options),
            Err(ExpressionError::TooFewParameters("+", 2, 1)),
        );
    }

    #[test]
    fn leading_double_dot_error_tail_starts_at_the_first_dot() {
        let options = WikidotParserFunctionOptions::default();
        for (expression, expected) in [
            ("..1", "syntax error near `..1`"),
            ("..", "syntax error near `..`"),
            (".x", "syntax error near `.x`"),
            (".. 1", "syntax error near `.. 1`"),
            ("1+..2", "syntax error near `..2`"),
        ] {
            assert_eq!(
                evaluate(expression, options).unwrap_err().runtime_message(),
                Some(expected.to_owned()),
                "{expression}",
            );
        }
    }

    #[test]
    fn syntax_near_message_truncates_tail_to_ten_characters() {
        let options = WikidotParserFunctionOptions::default();
        for (expression, expected) in [
            ("{$custom} == 1", "syntax error near `{$custom} `"),
            ("{$rainy} == (true)", "syntax error near `{$rainy} =`"),
            ("{$yellow} == (true)", "syntax error near `{$yellow} `"),
            ("{$blue} == (true)", "syntax error near `{$blue} ==`"),
            ("{$minimal} == (true)", "syntax error near `{$minimal}`"),
            ("1|YES|NO", "syntax error near `|YES|NO`"),
            ("1===1", "syntax error near `=1`"),
            ("1 ? 2 : 3", "syntax error near `? 2 : 3`"),
            ("1 \"abcdefghijklmnop\"", "syntax error near `\"abcdefghi`"),
        ] {
            assert_eq!(
                evaluate(expression, options).unwrap_err().runtime_message(),
                Some(expected.to_owned()),
                "{expression}",
            );
        }
    }

    #[test]
    fn rparen_followed_by_constant_reports_too_many_values() {
        // Live-backed REFCORR102 (wikidot-php-reference#130, superseding refcorr91
        // var-2342-expr-rparen-const): `)` followed by a constant like `PI` does not
        // insert implicit multiplication and fails with a stack error.
        let options = WikidotParserFunctionOptions::default();
        let err = evaluate("(2)PI", options).unwrap_err();
        assert_eq!(err, ExpressionError::TooManyValues);
        assert_eq!(
            err.runtime_message().as_deref(),
            Some("run-time error: too many values in the stack"),
        );
    }

    #[test]
    fn refcorr285_null_unary_propagation_and_falsy_divisors() {
        // Live-backed REFCORR285 (#807): unary operators propagate null instead of
        // coercing to 0/1, and division/modulo by null or false returns false
        // instead of raising division/rest-division by zero.
        let options = WikidotParserFunctionOptions::default();

        for expression in [
            "!null", "+null", "-null", "!!null", "!+null", "!-null", "+-null", "---null",
        ] {
            assert_eq!(
                evaluate(expression, options),
                Ok(Value::Null),
                "{expression}"
            );
            assert_eq!(format_value(evaluate(expression, options).unwrap()), "");
        }

        assert_eq!(evaluate("1 + !null", options), number(1.0));
        assert_eq!(
            evaluate("(!null) == null", options),
            Ok(Value::Boolean(true))
        );
        assert_eq!(
            evaluate("(!null) == false", options),
            Ok(Value::Boolean(true))
        );
        assert_eq!(
            evaluate("(!null) == true", options),
            Ok(Value::Boolean(false))
        );

        for expression in [
            "1 / null",
            "1 / false",
            "0 / null",
            "null / null",
            "5 / (1 == 2)",
            "5 / (!null)",
            "1 % null",
            "1 % false",
            "0 % null",
            "5 % (1 == 2)",
            "5 % (!null)",
        ] {
            assert_eq!(
                evaluate(expression, options),
                Ok(Value::Boolean(false)),
                "{expression}",
            );
        }

        assert_eq!(
            evaluate("1 / 0", options),
            Err(ExpressionError::DivisionByZero)
        );
        assert_eq!(
            evaluate("1 / 0.0", options),
            Err(ExpressionError::DivisionByZero)
        );
        assert_eq!(
            evaluate("1 % 0", options),
            Err(ExpressionError::RemainderByZero)
        );
        assert_eq!(
            evaluate("1 % 0.0", options),
            Err(ExpressionError::RemainderByZero)
        );
    }

    #[test]
    fn lexical_prescan_precedence_and_ten_byte_utf8_syntax_tail() {
        let options = WikidotParserFunctionOptions::default();
        for (expression, expected) in [
            ("1 + 日本語", "syntax error near `日本語`"),
            (
                "1 \"あいうえおかきくけこさしすせそ\"",
                "syntax error near `\"あいう`",
            ),
            (
                "1 あいうえおかきくけこ",
                "syntax error near `あいう\u{fffd}`",
            ),
            ("日本語 + 1", "syntax error near `日本語 `"),
            ("(1 + 日本語)", "syntax error near `日本語)`"),
            ("(1 + 日本語", "syntax error near `日本語`"),
            ("abs(日本語)", "syntax error near `日本語)`"),
            ("1/0 + 日本語", "syntax error near `日本語`"),
            (") + 日本語", "syntax error near `日本語`"),
            ("foo + 日本語", "syntax error near `日本語`"),
            ("1 + 2 * 🎉🎊🎈", "syntax error near `🎉🎊\u{fffd}`"),
            ("éééééé", "syntax error near `ééééé`"),
            ("a + éééééé", "syntax error near `ééééé`"),
            ("1/0 + @", "syntax error near `@`"),
            (") + @", "syntax error near `@`"),
            ("foo + @", "syntax error near `@`"),
            ("(1 + @", "syntax error near `@`"),
            ("1/0 + .", "syntax error near `.`"),
            (", + 日本語", "syntax error near `日本語`"),
            (", + @", "syntax error near `@`"),
            ("1 + aあいうえお", "syntax error near `あいう\u{fffd}`"),
            ("1 + 2あいうえお", "syntax error near `あいう\u{fffd}`"),
        ] {
            let error = evaluate(expression, options).expect_err(expression);
            assert_eq!(
                error.runtime_message().as_deref(),
                Some(expected),
                "{expression}",
            );
        }
    }

    fn eval_display(expression: &str) -> String {
        let options = WikidotParserFunctionOptions::default();
        match evaluate(expression, options) {
            Ok(value) => format_value(value),
            Err(err) => err.runtime_message().unwrap_or_default(),
        }
    }

    #[test]
    fn wikidot_refcorr290_parity() {
        let cases: &[(&str, &str)] = &[
            ("Null", ""),
            ("nUlL", ""),
            ("NULL", ""),
            ("NuLl", ""),
            ("Null + 1", "1"),
            ("5 / Null", "false"),
            ("5 % nUlL", "false"),
            ("Null == false", "true"),
            ("abs(Null)", "0"),
            ("min(Null, -1)", "0"),
            ("max(nUlL, -1)", "-1"),
            ("-0", "0"),
            ("-0.0", "0"),
            ("0 * -1", "-0"),
            ("-1 * 0", "-0"),
            ("-1 / (10^309)", "-0"),
            ("-0.0 * 1", "0"),
            ("-(0 * -1)", "0"),
            ("0 / -1", "-0"),
            ("-0 / 1", "0"),
            ("0 / -2", "-0"),
            ("-1 * 0.0", "-0"),
            ("0.0 * -0.5", "-0"),
            ("abs(0 * -1)", "0"),
            ("+(0 * -1)", "0"),
            ("!(0 * -1)", "1"),
            ("(0 * -1) == 0", "true"),
            ("(0 * -1) < 0", "false"),
            ("min(0, 0 * -1)", "0"),
            ("max(0, 0 * -1)", "0"),
            ("(0 * -1) + 0", "0"),
            ("(0 * -1) - 0", "-0"),
            ("(2)abs(-3)", "run-time error: too many values in the stack"),
            (
                "(2)min(1,2)",
                "run-time error: too many values in the stack",
            ),
            (
                "(2)max(1,2)",
                "run-time error: too many values in the stack",
            ),
            ("2(3)", "6"),
            ("(2)(3)", "6"),
            ("(2)3", "6"),
            ("(2)PI", "run-time error: too many values in the stack"),
            ("(2)Null", "run-time error: too many values in the stack"),
            ("(2) * abs(-3)", "6"),
            ("(abs(-2))(3)", "6"),
            (
                "(abs(-2))abs(-3)",
                "run-time error: too many values in the stack",
            ),
        ];
        for (expr, expected) in cases {
            assert_eq!(eval_display(expr), *expected, "{expr}");
        }
        let options = WikidotParserFunctionOptions::default();
        assert!(!truthy(evaluate("0 * -1", options).unwrap()));
        assert!(!truthy(evaluate("-1 / (10^309)", options).unwrap()));
    }

    #[test]
    fn wikidot_refcorr291_parity() {
        let cases: &[(&str, &str)] = &[
            ("max(0 * -1,)", "0"),
            ("min(0 * -1,)", "0"),
            ("max(,0 * -1)", "0"),
            ("min(,0 * -1)", "0"),
            ("max(0 * -1, 0)", "-0"),
            ("max(0, 0 * -1)", "0"),
            (
                "1 + max(0 * -1,)",
                r#"run-time error: too few parameters for operator "+" (2 -> 1)"#,
            ),
            (
                "10 + min(0 * -1,)",
                r#"run-time error: too few parameters for operator "+" (2 -> 1)"#,
            ),
            (
                "1 + max(, 0 * -1)",
                r#"run-time error: too few parameters for operator "+" (2 -> 1)"#,
            ),
            ("max(-1,)", "-1"),
            ("min(1,)", "0"),
            ("max(-5,)", "-5"),
            ("min(,)", "0"),
            ("max(,)", "0"),
            ("min(,,)", "0"),
            ("max(,,)", "0"),
            ("min(1,,2)", "0"),
            ("max(-3,,-1)", "-1"),
            ("min(1, 2,)", "0"),
            ("max(-5, -2,)", "-2"),
            ("min(, -5, -2)", "0"),
            ("max(, -5, -2)", "-2"),
        ];
        for (expr, expected) in cases {
            assert_eq!(eval_display(expr), *expected, "{expr}");
        }
        let options = WikidotParserFunctionOptions::default();
        assert!(!truthy(evaluate("max(0 * -1,)", options).unwrap()));
        assert!(truthy(evaluate("max(-5,)", options).unwrap()));
        assert!(!truthy(evaluate("min(1,)", options).unwrap()));
    }
}

#[cfg(test)]
mod targeted_tests {
    use super::*;

    #[test]
    fn evaluate_error_and_operator_boundaries() {
        let options = WikidotParserFunctionOptions::default();
        assert!(matches!(
            evaluate(&"1".repeat(MAX_EXPRESSION_BYTES + 1), options),
            Err(ExpressionError::ResourceLimit)
        ));
        assert!(matches!(
            evaluate("() 1", options),
            Err(ExpressionError::Invalid)
        ));
        assert!(matches!(
            evaluate("*", options),
            Err(ExpressionError::TooFewParameters("*", 2, 0))
        ));
        assert!(matches!(
            evaluate("* *", options),
            Err(ExpressionError::TooFewParameters("*", 2, 0))
        ));
        assert!(matches!(
            evaluate("* 1", options),
            Err(ExpressionError::TooFewParameters("*", 2, 1))
        ));
        assert!(matches!(
            evaluate("* ()", options),
            Err(ExpressionError::TooFewParameters("*", 2, 0))
        ));
        assert!(matches!(
            evaluate("* .x", options),
            Err(ExpressionError::SyntaxNear(tail)) if tail == ".x"
        ));
        assert!(matches!(
            evaluate("* (1", options),
            Err(ExpressionError::UnclosedParenthesis)
        ));
        assert!(matches!(
            evaluate("", options),
            Err(ExpressionError::Invalid)
        ));
        assert!(matches!(
            evaluate(",", options),
            Err(ExpressionError::MisplacedComma)
        ));
        assert!(matches!(
            evaluate("1 2 ", options),
            Err(ExpressionError::TooManyValues)
        ));
        assert!(matches!(
            evaluate("1)", options),
            Err(ExpressionError::UnexpectedRightParen)
        ));
        assert!(matches!(
            evaluate("1 ,", options),
            Err(ExpressionError::MisplacedComma)
        ));
        assert!(matches!(
            evaluate("1 ?", options),
            Err(ExpressionError::SyntaxNear(tail)) if tail == "?"
        ));
        assert_eq!(evaluate("(())", options), Ok(Value::Null));
        assert!(matches!(
            evaluate("(1,2)", options),
            Err(ExpressionError::TooManyValues)
        ));
        assert_eq!(evaluate("()", options), Ok(Value::Null));
        assert_eq!(
            evaluate("!", options),
            Err(ExpressionError::TooFewParameters("!", 1, 0))
        );
        assert_eq!(
            evaluate("-", options),
            Err(ExpressionError::TooFewParameters("-", 1, 0))
        );
        assert_eq!(
            evaluate("+", options),
            Err(ExpressionError::TooFewParameters("+", 1, 0))
        );
        assert_eq!(
            evaluate("1/0", options),
            Err(ExpressionError::DivisionByZero)
        );
        assert_eq!(
            evaluate("1%0", options),
            Err(ExpressionError::RemainderByZero)
        );
        let zero = WikidotParserFunctionOptions {
            zero_operator_policy: WikidotZeroOperatorPolicy::ReplaceOperationWithZero,
        };
        assert_eq!(evaluate("1/0", zero), Ok(Value::Number(0.0)));
        assert_eq!(evaluate("1%0", zero), Ok(Value::Number(0.0)));
        assert_eq!(evaluate("1/0.5", options), Ok(Value::Number(2.0)));
        assert_eq!(evaluate("1%0.5", options), Ok(Value::Boolean(false)));
        assert_eq!(evaluate("1/true", options), Ok(Value::Number(1.0)));
        assert_eq!(evaluate("1/null", options), Ok(Value::Boolean(false)));
        assert_eq!(evaluate("2(3)", options), Ok(Value::Number(6.0)));
        assert_eq!(evaluate("(2)3", options), Ok(Value::Number(6.0)));
        assert_eq!(
            evaluate("abs()", options),
            Err(ExpressionError::TooFewArguments("abs".to_owned(), 1, 0))
        );
        assert_eq!(
            evaluate("abs(1,2)", options),
            Err(ExpressionError::TooManyArguments("abs".to_owned(), 1, 2))
        );
        assert_eq!(
            evaluate("min(1)", options),
            Err(ExpressionError::TooFewArguments("min".to_owned(), 2, 1))
        );
        assert_eq!(
            evaluate("PI", options),
            Ok(Value::Number(std::f64::consts::PI))
        );
        assert_eq!(evaluate("true", options), Ok(Value::Boolean(true)));
        assert_eq!(evaluate("false", options), Ok(Value::Boolean(false)));
        assert_eq!(evaluate("NULL", options), Ok(Value::Null));
        assert_eq!(evaluate("1+2*3^2", options), Ok(Value::Number(19.0)));
        assert_eq!(
            evaluate("1 . 2", options),
            Err(ExpressionError::SyntaxNear(". 2".to_owned()))
        );
        assert_eq!(
            evaluate(".", options),
            Err(ExpressionError::SyntaxNear(".".to_owned()))
        );
        assert!(matches!(
            evaluate("(1,", options),
            Err(ExpressionError::UnclosedParenthesis)
        ));
        assert!(matches!(
            evaluate("abs(1", options),
            Err(ExpressionError::UnclosedParenthesis)
        ));
        assert!(matches!(
            evaluate("abs(", options),
            Err(ExpressionError::UnclosedParenthesis)
        ));
        assert!(matches!(
            evaluate("(1", options),
            Err(ExpressionError::UnclosedParenthesis)
        ));
        assert!(matches!(
            evaluate("1 2", options),
            Err(ExpressionError::TooManyValues)
        ));
        assert_eq!(evaluate("abs(-2)", options), Ok(Value::Number(2.0)));
        assert_eq!(evaluate("min(1,2,3)", options), Ok(Value::Number(1.0)));
        assert_eq!(evaluate("max(1,2,3)", options), Ok(Value::Number(3.0)));
        assert_eq!(
            evaluate("!", options),
            Err(ExpressionError::TooFewParameters("!", 1, 0))
        );
        assert_eq!(evaluate("-null", options), Ok(Value::Null));
        assert_eq!(evaluate("+null", options), Ok(Value::Null));
        assert_eq!(evaluate("!null", options), Ok(Value::Null));
        assert_eq!(
            evaluate("abs(,)", options),
            Err(ExpressionError::TooManyArguments("abs".to_owned(), 1, 2))
        );
    }
}

#[cfg(test)]
mod targeted_expression_tests {
    use super::*;

    #[test]
    fn evaluate_syntax_and_format_edges() {
        let options = WikidotParserFunctionOptions::default();
        for expression in [
            "* )",
            "* ,",
            "* (",
            "* (1",
            "1 +",
            "1 + )",
            "1 + (",
            "1 + (2",
            "@",
            "1 @",
            "1,",
            "1 .",
            "1..",
            "(1))",
            ".a",
            "(.)",
            "1?",
            "1 + ?",
            "1+2)",
            "2(3).5",
            "(2) .5",
            "(1,2",
            "1, ",
            "1,,2",
            "1 + 2 3",
            "1 + )2",
            "((1)",
            "abs(1,2,3)",
            "min(1,2,3,4)",
            "foo(1)",
            "PI()",
            "1/0.0",
            "1%0.0",
        ] {
            let _ = evaluate(expression, options);
        }
        assert_eq!(format_number(f64::NEG_INFINITY), "-INF");
        assert_eq!(format_number(f64::INFINITY), "INF");
        assert_eq!(format_number(f64::NAN), "NAN");
        assert_eq!(format_number(-0.0), "-0");
        assert_eq!(format_number(0.0), "0");
        assert_eq!(format_number(123456789012.0), "123456789012");
        assert!(format_number(1e20).contains('E'));
        assert!(format_number(1e-10).contains('E'));
        assert_eq!(format_value(Value::Boolean(true)), "true");
        assert_eq!(format_value(Value::Null), "");
        assert!(compare_values(
            ">=",
            Value::Boolean(true),
            Value::Boolean(false)
        ));
        assert!(compare_values("<=", Value::Null, Value::Number(0.0)));
        assert!(compare_values("==", Value::Number(1.0), Value::Number(1.0)));
        assert!(compare_values("!=", Value::Number(1.0), Value::Number(2.0)));
        assert!(compare_values(">", Value::Number(2.0), Value::Number(1.0)));
        assert!(compare_values("<", Value::Number(1.0), Value::Number(2.0)));
        assert_eq!(leading_identifier(""), None);
        assert_eq!(leading_identifier("_x"), Some("_x"));
        assert!(leading_number(".5"));
        assert!(!leading_number("."));
        assert_eq!(syntax_tail("a\u{0}b", 0), "ab");
    }

    fn new_parser(input: &[u8]) -> ExpressionParser<'_> {
        ExpressionParser {
            input,
            offset: 0,
            operations: 0,
            parentheses: 0,
            extra_stack_values: 0,
            value_stack: Vec::new(),
            options: WikidotParserFunctionOptions::default(),
        }
    }

    #[test]
    fn operator_rhs_can_consume_the_pushed_left_operand() {
        let options = WikidotParserFunctionOptions::default();
        for (expression, operator) in [
            ("1 || min(1,)", "||"),
            ("1 && min(1,)", "&&"),
            ("1 >= min(1,)", ">="),
            ("1 - min(1,)", "-"),
            ("1 * min(1,)", "*"),
            ("1 / min(1,)", "/"),
            ("1 % min(1,)", "%"),
            ("1 ^ min(1,)", "^"),
            ("1 (min(1,))", "*"),
        ] {
            assert_eq!(
                evaluate(expression, options),
                Err(ExpressionError::TooFewParameters(operator, 2, 1)),
                "{expression}",
            );
        }
    }

    #[test]
    fn evaluate_reports_missing_operand_and_trailing_syntax() {
        let options = WikidotParserFunctionOptions::default();
        assert_eq!(
            evaluate("(1,)", options),
            Err(ExpressionError::SyntaxNear(")".to_owned())),
        );
        assert_eq!(
            evaluate("1 !2", options),
            Err(ExpressionError::SyntaxNear("!2".to_owned())),
        );
        assert_eq!(
            evaluate("* ()", options),
            Err(ExpressionError::TooFewParameters("*", 2, 0)),
        );
        assert_eq!(
            evaluate("* .x", options),
            Err(ExpressionError::SyntaxNear(".x".to_owned())),
        );
        assert_eq!(
            evaluate(".x", options),
            Err(ExpressionError::SyntaxNear(".x".to_owned())),
        );
        assert_eq!(evaluate("(())", options), Ok(Value::Null));
        assert_eq!(
            evaluate("(1, 2)", options),
            Err(ExpressionError::TooManyValues)
        );
    }

    #[test]
    fn direct_parser_helpers_cover_dot_unclosed_and_token_edges() {
        assert_eq!(
            new_parser(b".").parse_primary(),
            Err(ExpressionError::SyntaxNear(".".to_owned())),
        );
        assert_eq!(
            new_parser(b".x").parse_primary(),
            Err(ExpressionError::Invalid),
        );
        assert_eq!(
            new_parser(b".").parse_number(),
            Err(ExpressionError::Invalid),
        );
        assert_eq!(
            new_parser(b" ").parse_function_arg(),
            Err(ExpressionError::UnclosedParenthesis),
        );
        assert_eq!(
            new_parser(b"(-").parse_primary(),
            Err(ExpressionError::TooFewParameters("-", 1, 0)),
        );
        assert_eq!(
            new_parser(b"(1, -").parse_primary(),
            Err(ExpressionError::TooFewParameters("-", 1, 0)),
        );
        assert_eq!(
            new_parser(b"@").unclosed_paren_error(),
            ExpressionError::SyntaxNear("@".to_owned()),
        );
        assert!(new_parser(b"").starts_valid_token());
        assert!(new_parser(b"(").starts_valid_token());
        assert!(new_parser(b"*").starts_valid_token());
        assert!(!new_parser(b"@").starts_valid_token());
        assert_eq!(
            invalid_expression_error(".x", 0),
            ExpressionError::SyntaxNear(".x".to_owned()),
        );
    }

    #[test]
    fn numeric_compare_and_integer_formatting_edges() {
        assert!(compare_values(">=", Value::Number(2.0), Value::Number(1.0),));
        assert_eq!(format_number(1.0), "1");
    }
}
