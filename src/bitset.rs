/*
 * bitset.rs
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

#[derive(Debug, Default, Clone)]
pub(crate) struct Bitset {
    words: Vec<u64>,
}

impl Bitset {
    pub(crate) fn new() -> Self {
        Bitset::default()
    }

    pub(crate) fn with_len(len: usize) -> Self {
        Bitset {
            words: vec![0; len.div_ceil(u64::BITS as usize)],
        }
    }

    pub(crate) fn set(&mut self, index: usize) {
        self.words[index / u64::BITS as usize] |= 1 << (index % u64::BITS as usize);
    }

    pub(crate) fn set_grow(&mut self, index: usize) {
        let word = index / u64::BITS as usize;
        if self.words.len() <= word {
            self.words.resize(word + 1, 0);
        }
        self.words[word] |= 1 << (index % u64::BITS as usize);
    }

    pub(crate) fn get(&self, index: usize) -> bool {
        self.words
            .get(index / u64::BITS as usize)
            .is_some_and(|word| word & (1 << (index % u64::BITS as usize)) != 0)
    }
}
