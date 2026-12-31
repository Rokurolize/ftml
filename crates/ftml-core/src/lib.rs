/*
 * ftml-core/src/lib.rs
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

#[macro_use]
extern crate maplit;

#[macro_use]
extern crate serde;

#[macro_use]
extern crate serde_repr;

#[macro_use]
extern crate str_macro;

#[macro_export]
macro_rules! cow {
    ($value:expr $(,)?) => {{ std::borrow::Cow::Borrowed($value) }};
}

pub mod data;
pub mod id_prefix;
pub mod layout;
pub mod next_index;
pub mod non_empty_vec;
pub mod settings;
pub mod utf16;
pub mod wikidot_code;
pub mod wikidot_literal;
pub mod wikidot_raw_escape;

#[doc(hidden)]
pub mod work;

pub type VariableMap<'t> =
    std::collections::BTreeMap<std::borrow::Cow<'t, str>, std::borrow::Cow<'t, str>>;
