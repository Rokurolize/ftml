/*
 * render/html/buffer.rs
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

#[inline]
fn reserve_controlled(buffer: &mut String, additional: usize) {
    let len = buffer.len();
    let required = len.saturating_add(additional);
    if required > buffer.capacity() {
        let target = required.saturating_add(len / 32).saturating_add(64);
        buffer.reserve_exact(target - len);
    }
}

#[inline]
pub fn push_str(buffer: &mut String, value: &str) {
    reserve_controlled(buffer, value.len());
    buffer.push_str(value);
}

#[inline]
pub fn push_char(buffer: &mut String, value: char) {
    reserve_controlled(buffer, value.len_utf8());
    buffer.push(value);
}
