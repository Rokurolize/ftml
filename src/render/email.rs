/*
 * render/email.rs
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

fn wikidot_obfuscate_email(email: &str, label: &[u8]) -> String {
    let mut joined = Vec::with_capacity(email.len() + label.len() + 1);
    joined.extend(email.bytes().rev());
    joined.push(b'#');
    joined.extend_from_slice(label);
    for byte in &mut joined {
        if *byte == b'@' {
            *byte = b'|';
        }
    }
    String::from_utf8_lossy(&joined).into_owned()
}

pub(crate) fn wikidot_obfuscated_email(email: &str) -> String {
    if !email.contains('@') {
        return email.to_owned();
    }
    let label = email.bytes().rev().collect::<Vec<u8>>();
    wikidot_obfuscate_email(email, &label)
}

pub(crate) fn wikidot_obfuscated_email_described(
    email: &str,
    label: &str,
    newline_placeholders: &[usize],
) -> String {
    if newline_placeholders.is_empty() {
        let label = label.bytes().rev().collect::<Vec<u8>>();
        return wikidot_obfuscate_email(email, &label);
    }

    let segments: Vec<&str> = label.split('\n').collect();
    let mut reversed = Vec::with_capacity(label.len() + newline_placeholders.len() * 8);
    let (&last, rest) = segments
        .split_last()
        .expect("splitting a label always yields at least one segment");
    reversed.extend(last.bytes().rev());
    for (segment, index) in rest.iter().zip(newline_placeholders.iter()).rev() {
        let digits = index.to_string();
        reversed.extend_from_slice("\u{fffd}".as_bytes());
        reversed.extend(digits.bytes().rev());
        reversed.extend_from_slice("\u{fffd}".as_bytes());
        reversed.extend(segment.bytes().rev());
    }
    wikidot_obfuscate_email(email, &reversed)
}

pub(crate) fn wikidot_obfuscated_email_claimed(email: &str, index: usize) -> String {
    let digits = index.to_string();
    let mut label = Vec::with_capacity(digits.len() + 6);
    label.extend_from_slice("\u{fffd}".as_bytes());
    label.extend(digits.bytes().rev());
    label.extend_from_slice("\u{fffd}".as_bytes());
    wikidot_obfuscate_email(email, &label)
}

#[cfg(test)]
mod tests {
    use super::wikidot_obfuscated_email;

    #[test]
    fn wikidot_email_obfuscation_reverses_local_and_domain_independently() {
        assert_eq!(
            wikidot_obfuscated_email("support@wikidot.com"),
            "moc.todikiw|troppus#moc.todikiw|troppus",
        );
        assert_eq!(wikidot_obfuscated_email("not-an-email"), "not-an-email");
    }
}
