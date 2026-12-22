/*
 * includes/include_ref.rs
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

use ftml_core::VariableMap;
use ftml_core::data::PageRef;
use std::borrow::Cow;

pub type IncludeArguments<'t> = Vec<(Cow<'t, str>, Cow<'t, str>)>;

/// Represents an include block before it has been replaced with the fetched page.
///
/// It contains the page being included, as well as the variables passed to it in the include
/// block.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub struct IncludeRef<'t> {
    page_ref: PageRef,
    variables: VariableMap<'t>,
    #[serde(default)]
    arguments: IncludeArguments<'t>,
    #[serde(default)]
    spaced_empty_separator: bool,
}

impl<'t> IncludeRef<'t> {
    #[inline]
    pub fn new(page_ref: PageRef, variables: VariableMap<'t>) -> Self {
        let arguments = variables
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();

        IncludeRef {
            page_ref,
            variables,
            arguments,
            spaced_empty_separator: false,
        }
    }

    #[inline]
    pub fn with_arguments(
        page_ref: PageRef,
        variables: VariableMap<'t>,
        arguments: IncludeArguments<'t>,
    ) -> Self {
        IncludeRef {
            page_ref,
            variables,
            arguments,
            spaced_empty_separator: false,
        }
    }

    /// Records whether this include used a single separator followed by horizontal spacing and no arguments.
    pub fn with_spaced_empty_separator(mut self, spaced_empty_separator: bool) -> Self {
        self.spaced_empty_separator = spaced_empty_separator;
        self
    }

    #[inline]
    pub fn page_only(page_ref: PageRef) -> Self {
        IncludeRef::new(page_ref, VariableMap::new())
    }

    pub fn page_ref(&self) -> &PageRef {
        std::convert::identity(&self.page_ref)
    }

    pub fn variables(&self) -> &VariableMap<'t> {
        &self.variables
    }

    pub fn arguments(&self) -> &IncludeArguments<'t> {
        &self.arguments
    }

    /// Returns whether this include used a single separator followed by horizontal spacing and no arguments.
    pub fn has_spaced_empty_separator(&self) -> bool {
        self.spaced_empty_separator
    }
}

impl<'t> From<IncludeRef<'t>> for (PageRef, VariableMap<'t>) {
    fn from(include: IncludeRef<'t>) -> (PageRef, VariableMap<'t>) {
        (include.page_ref, include.variables)
    }
}

impl<'t> From<IncludeRef<'t>> for (PageRef, IncludeArguments<'t>) {
    fn from(include: IncludeRef<'t>) -> (PageRef, IncludeArguments<'t>) {
        (include.page_ref, include.arguments)
    }
}

#[test]
fn to_owned() {
    let page_ref_1 = PageRef::page_only("scp-001");
    let page_ref_2 = page_ref_1.clone();
    assert_eq!(page_ref_1, page_ref_2);

    let include_ref_1 = IncludeRef::new(page_ref_1, VariableMap::new());
    let include_ref_2: IncludeRef<'static> = include_ref_1.to_owned();
    assert_eq!(include_ref_1, include_ref_2);
    assert_eq!(include_ref_1.page_ref(), &page_ref_2);
    assert!(include_ref_1.variables().is_empty());
    assert!(!include_ref_1.has_spaced_empty_separator());

    let (page_ref, variables): (PageRef, VariableMap) = include_ref_2.into();
    assert_eq!(page_ref, page_ref_2);
    assert!(variables.is_empty());
}

#[test]
fn deserialize_without_spaced_empty_separator_defaults_to_false() {
    let mut value =
        serde_json::to_value(IncludeRef::page_only(PageRef::page_only("scp-001")))
            .expect("include reference should serialize");
    value
        .as_object_mut()
        .expect("include reference should serialize as an object")
        .remove("spaced-empty-separator");

    let include: IncludeRef<'static> = serde_json::from_value(value)
        .expect("legacy include reference should deserialize");

    assert!(!include.has_spaced_empty_separator());
}

#[test]
fn new_populates_arguments_from_variables() {
    let mut variables = VariableMap::new();
    variables.insert(Cow::Borrowed("a"), Cow::Borrowed("1"));
    let include = IncludeRef::new(PageRef::page_only("scp-001"), variables);
    assert_eq!(
        include.arguments(),
        &[(Cow::Borrowed("a"), Cow::Borrowed("1"))]
    );
}
