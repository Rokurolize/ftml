/*
 * id_prefix.rs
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

pub fn is_id_whitespace(character: char) -> bool {
    matches!(character, ' ' | '\t' | '\n' | '\r')
}

pub fn isolate_ids_filtered(
    id_string: &str,
    mut keep: impl FnMut(usize, char) -> bool,
) -> String {
    const PREFIX: &str = "u-";
    if id_string.is_empty() {
        return String::new();
    }

    let mut collapsed = String::with_capacity(id_string.len());
    let mut pending_space = false;
    let mut started = false;
    for (index, ch) in id_string.char_indices() {
        if matches!(ch, '\u{000b}' | '\u{000c}') {
            continue;
        }
        if is_id_whitespace(ch) {
            if started {
                pending_space = true;
            }
            continue;
        }
        if !keep(index, ch) {
            continue;
        }
        if pending_space {
            collapsed.push(' ');
            pending_space = false;
        }
        started = true;
        collapsed.push(ch);
    }
    if collapsed.is_empty() {
        return PREFIX.to_owned();
    }
    // A leading space means the value does not already start with `u-`.
    // ` u-a` becomes `u- u-a`. `u- a` already starts with the prefix.
    if id_string.starts_with(PREFIX) {
        return collapsed;
    }

    let mut isolated_ids = String::with_capacity(collapsed.len() + PREFIX.len() + 1);
    isolated_ids.push_str(PREFIX);
    if id_string
        .trim_start_matches(['\u{000b}', '\u{000c}'])
        .starts_with(is_id_whitespace)
    {
        isolated_ids.push(' ');
    }
    isolated_ids.push_str(&collapsed);
    isolated_ids
}

pub fn isolate_ids(id_string: &str) -> String {
    isolate_ids_filtered(id_string, |_, _| true)
}

#[test]
fn test_isolate_ids() {
    macro_rules! test {
        ($input:expr, $expected:expr) => {
            assert_eq!(
                isolate_ids($input),
                $expected,
                "Actual isolated ID string doesn't match expected",
            );
        };
    }

    test!("", "");
    test!("  ", "u-");
    test!(" ", "u-");
    test!("\ta", "u- a");
    test!("  a", "u- a");
    test!(" a ", "u- a");
    test!(" a b", "u- a b");
    test!("u- a", "u- a");
    test!("apple", "u-apple");
    test!("apple banana", "u-apple banana");
    test!("apple  banana", "u-apple banana");
    test!(" apple  banana", "u- apple banana");
    test!(" apple   banana ", "u- apple banana");
    test!("apple banana cherry", "u-apple banana cherry");
    test!("  apple  banana\tcherry", "u- apple banana cherry");
    test!("u-apple", "u-apple");
    test!("u-apple banana cherry", "u-apple banana cherry");
    test!("u-apple u-banana cherry", "u-apple u-banana cherry");
    test!("u-apple u-banana u-cherry", "u-apple u-banana u-cherry");
    test!("apple u-banana cherry", "u-apple u-banana cherry");
    test!("u-", "u-");
    test!("u-u-apple", "u-u-apple");
    test!(" u-a", "u- u-a");
    test!("a\u{000b}b", "u-ab");
    test!("a\u{000c}b", "u-ab");
    test!("a\u{000b}\u{000b}b", "u-ab");
    test!("a\u{000c}\u{000c}b", "u-ab");
    test!("a \u{000b}\u{000c} b", "u-a b");
    test!("\u{000b}a", "u-a");
    test!("a\u{000b}", "u-a");
    test!("\u{000c}a\u{000c}", "u-a");
    test!("\u{000b}\u{000c}", "u-");
    test!("\u{000b}u-a", "u-u-a");
    test!("\u{000c}u-a", "u-u-a");
    test!("u-a\u{000b}b", "u-ab");
    test!("\u{000b} a", "u- a");
    test!("\u{000b} u-a", "u- u-a");
    test!("  u-x", "u- u-x");
    test!("a\u{2003}b", "u-a\u{2003}b");
    test!("a\u{00a0}b", "u-a\u{00a0}b");
    test!("a\u{3000}b", "u-a\u{3000}b");
    test!("\u{2003}a", "u-\u{2003}a");
    test!("a\u{2003}", "u-a\u{2003}");
    test!("\u{00a0}", "u-\u{00a0}");
    test!("a \u{2003}  b\u{00a0}", "u-a \u{2003} b\u{00a0}");
    test!("u-a\u{2003}b", "u-a\u{2003}b");
}
