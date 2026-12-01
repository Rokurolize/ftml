/*
 * next_index.rs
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

pub trait NextIndex<Kind> {
    fn next(&mut self) -> Option<usize>;
}

#[derive(Debug)]
pub struct TableOfContentsIndex;

#[derive(Debug)]
pub struct Incrementer(Option<usize>);

impl Incrementer {
    pub fn disabled() -> Self {
        Incrementer(None)
    }
}

impl Default for Incrementer {
    fn default() -> Self {
        Incrementer(Some(0))
    }
}

impl NextIndex<TableOfContentsIndex> for Incrementer {
    fn next(&mut self) -> Option<usize> {
        match self.0 {
            None => None,
            Some(ref mut value) => {
                let index = *value;
                *value += 1;
                Some(index)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incrementer_defaults_and_disabled_paths() {
        let mut enabled = Incrementer::default();
        assert_eq!(enabled.next(), Some(0));
        assert_eq!(enabled.next(), Some(1));

        let mut disabled = Incrementer::disabled();
        assert_eq!(disabled.next(), None);
    }
}
