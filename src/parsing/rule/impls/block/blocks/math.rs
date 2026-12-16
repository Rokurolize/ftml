/*
 * parsing/rule/impls/block/blocks/math.rs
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

pub const BLOCK_MATH: BlockRule = BlockRule {
    name: "block-math",
    accepts_names: &["math"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines: true,
    parse_fn,
};

fn parse_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &'t str,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Parsing math block (name '{name}', in-head {in_head})");
    assert!(!flag_star, "User doesn't allow star flag");
    assert!(!flag_score, "User doesn't allow score flag");
    assert_block_name(&BLOCK_MATH, name);

    let name = parser.get_head_value(&BLOCK_MATH, in_head, |_, value| {
        Ok(value.map(|s| cow!(s.trim())))
    })?;

    let latex_source = parser.get_body_text(&BLOCK_MATH)?.trim();
    if latex_source.is_empty()
        || contains_forbidden_latex_command(latex_source.as_bytes())
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }

    let element = Element::Math {
        name,
        latex_source: cow!(latex_source),
    };

    ok!(element)
}

fn is_pcre_ascii_whitespace(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

fn contains_forbidden_latex_command(bytes: &[u8]) -> bool {
    const COMMANDS: [&[u8]; 2] = [b"include", b"input"];

    for start in 0..bytes.len() {
        if !bytes[start].eq_ignore_ascii_case(&b'i') {
            continue;
        }
        let tail = &bytes[start..];
        for command in COMMANDS {
            if tail.len() > command.len()
                && tail[..command.len()].eq_ignore_ascii_case(command)
            {
                let mut idx = command.len();
                while idx < tail.len() && is_pcre_ascii_whitespace(tail[idx]) {
                    idx += 1;
                }
                if tail.get(idx) == Some(&b'{') {
                    return true;
                }
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::contains_forbidden_latex_command;

    #[test]
    fn rejects_forbidden_include_and_input_commands() {
        let rejected = [
            r"\include{x}",
            r"\input{x}",
            r"\INCLUDE{x}",
            r"\InPuT{x}",
            r"x \include{x} y",
            "\\include {x}",
            "\\include\t{x}",
            "\\include\n{x}",
            "\\include\x0b{x}",
            "\\include\x0c{x}",
            "include{x}",
            "input{x}",
            "foo_include{x}",
        ];
        for body in rejected {
            assert!(
                contains_forbidden_latex_command(body.as_bytes()),
                "expected forbidden command to be rejected: {body:?}"
            );
        }
    }

    #[test]
    fn allows_non_command_include_and_input_prose() {
        let allowed = [
            "x + y = z",
            "include x",
            "input x",
            "include\u{00a0}{x}",
            "included{x}",
            "inputs{x}",
        ];
        for body in allowed {
            assert!(
                !contains_forbidden_latex_command(body.as_bytes()),
                "expected benign math body to be allowed: {body:?}"
            );
        }
    }
}
