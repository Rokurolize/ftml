/*
 * tree/attribute/mod.rs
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

mod safe;

use super::clone::string_to_owned;
use crate::id_prefix::isolate_ids;
use crate::parsing::parse_boolean;
use crate::settings::WikitextSettings;
use crate::url::normalize_href;
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::fmt::{self, Debug};
use unicase::UniCase;

pub use self::safe::{
    BOOLEAN_ATTRIBUTES, SAFE_ATTRIBUTE_PREFIXES, SAFE_ATTRIBUTES, URL_ATTRIBUTES,
    is_safe_attribute,
};

#[derive(Default, Clone, PartialEq, Eq)]
pub struct AttributeEntries<'t> {
    entries: Vec<(Cow<'t, str>, Cow<'t, str>)>,
}

#[derive(Debug)]
pub struct AttributeEntriesIter<'a, 't> {
    inner: std::slice::Iter<'a, (Cow<'t, str>, Cow<'t, str>)>,
}

impl<'a, 't> Iterator for AttributeEntriesIter<'a, 't> {
    type Item = (&'a Cow<'t, str>, &'a Cow<'t, str>);

    fn next(&mut self) -> Option<Self::Item> {
        self.inner.next().map(|(key, value)| (key, value))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl ExactSizeIterator for AttributeEntriesIter<'_, '_> {}

impl<'a, 't> IntoIterator for &'a AttributeEntries<'t> {
    type Item = (&'a Cow<'t, str>, &'a Cow<'t, str>);
    type IntoIter = AttributeEntriesIter<'a, 't>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'t> AttributeEntries<'t> {
    fn position(&self, key: &str) -> Result<usize, usize> {
        self.entries.binary_search_by(|(probe, _)| {
            let probe: &str = probe.as_ref();
            probe.cmp(key)
        })
    }

    pub fn get(&self, key: &str) -> Option<&Cow<'t, str>> {
        self.position(key).ok().map(|index| &self.entries[index].1)
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.position(key).is_ok()
    }

    pub(crate) fn get_mut(&mut self, key: &str) -> Option<&mut Cow<'t, str>> {
        self.position(key)
            .ok()
            .map(move |index| &mut self.entries[index].1)
    }

    pub(crate) fn insert(
        &mut self,
        key: Cow<'t, str>,
        value: Cow<'t, str>,
    ) -> Option<Cow<'t, str>> {
        match self.position(key.as_ref()) {
            Ok(index) => Some(std::mem::replace(&mut self.entries[index].1, value)),
            Err(index) => {
                self.entries.insert(index, (key, value));
                None
            }
        }
    }

    pub(crate) fn remove(&mut self, key: &str) -> Option<Cow<'t, str>> {
        self.position(key)
            .ok()
            .map(|index| self.entries.remove(index).1)
    }

    pub fn iter(&self) -> AttributeEntriesIter<'_, 't> {
        AttributeEntriesIter {
            inner: self.entries.iter(),
        }
    }

    pub fn keys(&self) -> impl Iterator<Item = &Cow<'t, str>> {
        self.entries.iter().map(|(key, _)| key)
    }

    pub fn values(&self) -> impl Iterator<Item = &Cow<'t, str>> {
        self.entries.iter().map(|(_, value)| value)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl Debug for AttributeEntries<'_> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl Serialize for AttributeEntries<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut map = serializer.serialize_map(Some(self.len()))?;
        for (key, value) in self {
            map.serialize_entry(key, value)?;
        }
        map.end()
    }
}

static EMPTY_ATTRIBUTE_ENTRIES: AttributeEntries<'static> = AttributeEntries {
    entries: Vec::new(),
};

#[derive(Default, Clone)]
pub struct AttributeMap<'t> {
    inner: Option<Box<AttributeMapData<'t>>>,
}

#[derive(Default, Clone)]
struct AttributeMapData<'t> {
    inner: AttributeEntries<'t>,
    order: Vec<Cow<'t, str>>,
    wikidot_ordered: bool,
    raw_nul_attributes: Vec<Cow<'t, str>>,
}

impl Serialize for AttributeMap<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        self.map().serialize(serializer)
    }
}

impl PartialEq for AttributeMap<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.map() == other.map()
    }
}

impl Eq for AttributeMap<'_> {}

impl<'t> AttributeMap<'t> {
    #[inline]
    pub fn new() -> Self {
        AttributeMap::default()
    }

    #[inline]
    fn data_mut(&mut self) -> &mut AttributeMapData<'t> {
        self.inner.get_or_insert_default()
    }

    #[inline]
    fn map(&self) -> &AttributeEntries<'t> {
        self.inner
            .as_ref()
            .map_or(&EMPTY_ATTRIBUTE_ENTRIES, |data| &data.inner)
    }

    #[inline]
    fn order(&self) -> &[Cow<'t, str>] {
        self.inner
            .as_ref()
            .map_or(&[], |data| data.order.as_slice())
    }

    pub fn from_arguments(arguments: &HashMap<UniCase<&'t str>, Cow<'t, str>>) -> Self {
        let mut attributes = AttributeMap::new();

        for (key, value) in arguments {
            if is_safe_attribute(*key)
                && let Some(value) = normalize_attribute_value(*key, Cow::clone(value))
            {
                let key = key.into_inner();
                let key = if key.bytes().any(|byte| byte.is_ascii_uppercase()) {
                    Cow::Owned(key.to_ascii_lowercase())
                } else {
                    Cow::Borrowed(key)
                };
                attributes.data_mut().inner.insert(key, value);
            }
        }

        attributes
    }

    pub fn insert(&mut self, attribute: &str, value: Cow<'t, str>) -> bool {
        if !is_safe_attribute(UniCase::ascii(attribute)) {
            return false;
        }

        let value = match normalize_attribute_value(UniCase::ascii(attribute), value) {
            Some(value) => value,
            None => return false,
        };

        if self.wikidot_ordered()
            && value.as_ref() == "0"
            && ["class", "style", "role", "type", "target"]
                .iter()
                .any(|name| attribute.eq_ignore_ascii_case(name))
        {
            return false;
        }

        if let Some(static_key) = interned_attribute_key(attribute) {
            self.insert_key(Cow::Borrowed(static_key), value);
            return true;
        }

        if attribute.bytes().any(|byte| byte.is_ascii_uppercase()) {
            let data = self.data_mut();
            if let Some(index) = data.inner.entries.iter().position(|(key, _)| {
                key.bytes().all(|byte| !byte.is_ascii_uppercase())
                    && key.eq_ignore_ascii_case(attribute)
            }) {
                data.inner.entries[index].1 = value;
                return true;
            }
            self.insert_key(Cow::Owned(attribute.to_ascii_lowercase()), value);
        } else if let Some(existing) = self.data_mut().inner.get_mut(attribute) {
            *existing = value;
        } else {
            self.insert_key(Cow::Owned(attribute.to_owned()), value);
        }
        true
    }

    pub(crate) fn insert_raw(&mut self, key: Cow<'t, str>, value: Cow<'t, str>) {
        self.insert_key(key, value);
    }

    pub(crate) fn mark_attribute_raw_nul(&mut self, attribute: &str) {
        let attribute = attribute.to_ascii_lowercase();
        let data = self.data_mut();
        if !data
            .raw_nul_attributes
            .iter()
            .any(|existing| existing.as_ref() == attribute)
        {
            data.raw_nul_attributes.push(Cow::Owned(attribute));
        }
    }

    #[cfg(any(feature = "html", test))]
    pub(crate) fn attribute_has_raw_nul(&self, attribute: &str) -> bool {
        self.inner.as_ref().is_some_and(|data| {
            data.raw_nul_attributes
                .iter()
                .any(|existing| existing.as_ref() == attribute)
        })
    }

    pub(crate) fn insert_wikidot_relative_href(&mut self, value: Cow<'t, str>) {
        self.insert_key(cow!("href"), value);
    }

    fn insert_key(&mut self, key: Cow<'t, str>, value: Cow<'t, str>) {
        let data = self.data_mut();
        if !data.inner.contains_key(key.as_ref())
            && !matches!(key.as_ref(), "id" | "class" | "style" | "role" | "type")
        {
            data.order.push(key.clone());
        }
        data.inner.insert(key, value);
    }

    pub fn set_wikidot_ordered(&mut self, wikidot_ordered: bool) {
        if wikidot_ordered {
            self.data_mut().wikidot_ordered = true;
        } else if let Some(data) = self.inner.as_mut() {
            data.wikidot_ordered = false;
        }
    }

    pub fn wikidot_ordered(&self) -> bool {
        self.inner.as_ref().is_some_and(|data| data.wikidot_ordered)
    }

    pub fn ordered_entries_wikidot(&self) -> Vec<(&Cow<'t, str>, &Cow<'t, str>)> {
        fn rank(key: &str) -> u8 {
            match key {
                "id" => 0,
                "class" => 1,
                "style" => 2,
                "role" => 3,
                "type" => 4,
                _ if key.starts_with("data-") => 5,
                _ => 6,
            }
        }

        let Some(data) = self.inner.as_ref() else {
            return Vec::new();
        };
        let ordinals: HashMap<&str, usize> = if data.order.is_empty() {
            HashMap::new()
        } else {
            let mut map = HashMap::with_capacity(data.order.len());
            for (index, key) in data.order.iter().enumerate() {
                map.entry(key.as_ref()).or_insert(index);
            }
            map
        };
        let ordinal = |key: &str| ordinals.get(key).copied();

        let mut entries: Vec<(&Cow<'t, str>, &Cow<'t, str>)> =
            data.inner.iter().collect();
        entries.sort_by(|(a_key, _), (b_key, _)| {
            rank(a_key)
                .cmp(&rank(b_key))
                .then_with(|| ordinal(a_key).cmp(&ordinal(b_key)))
                .then_with(|| a_key.cmp(b_key))
        });
        entries
    }

    #[cfg(any(feature = "html", test))]
    pub(crate) fn ordered_keys(&self) -> impl Iterator<Item = &Cow<'t, str>> {
        self.order()
            .iter()
            .filter(|key| self.map().contains_key(key.as_ref()))
    }

    pub(crate) fn insert_wikidot_iframe_attribute(
        &mut self,
        attribute: &str,
        value: Cow<'t, str>,
    ) {
        self.data_mut()
            .inner
            .insert(Cow::Owned(attribute.to_owned()), value);
    }

    #[inline]
    pub fn remove(&mut self, attribute: &str) -> Option<Cow<'t, str>> {
        self.inner
            .as_mut()
            .and_then(|data| data.inner.remove(attribute))
    }

    #[inline]
    pub fn get(&self) -> &AttributeEntries<'t> {
        self.map()
    }

    /// Whether the map carries no effective attribute: it is empty, or
    /// every entry is a non-`data-*` authored attribute whose value is empty or
    /// whitespace-only (live treats such a head as attributeless, e.g.
    /// an empty `[[div class=""]]` pair vanishes like a bare one, whereas
    /// `data-*=""` is preserved and keeps the element alive).
    /// Internal `data-ftml-` marker entries also count as effective,
    /// since another mechanism stamped them.
    #[inline]
    pub(crate) fn is_effectively_empty(&self) -> bool {
        self.map().iter().all(|(key, value)| {
            key.as_ref() == crate::tree::WIKIDOT_SCORED_DIV_MARKER
                || (!key.starts_with("data-") && value.trim().is_empty())
        })
    }

    fn drop_wikidot_falsy_zero_attributes(&mut self, settings: &WikitextSettings) {
        let Some(data) = self.inner.as_mut() else {
            return;
        };
        for key in ["class", "style", "role", "type", "target"] {
            if data
                .inner
                .get(key)
                .is_some_and(|value| value.as_ref() == "0")
            {
                data.inner.remove(key);
                data.order.retain(|existing| existing.as_ref() != key);
            }
        }
        if data.inner.get("id").is_some_and(|value| {
            value.as_ref() == "0"
                || (settings.isolate_user_ids && value.as_ref() == "u-0")
        }) {
            data.inner.remove("id");
            data.order.retain(|existing| existing.as_ref() != "id");
        }
    }

    pub fn isolate_id(&mut self, settings: &WikitextSettings) {
        if settings.layout.legacy() {
            self.drop_wikidot_falsy_zero_attributes(settings);
        }
        if settings.isolate_user_ids
            && let Some(data) = self.inner.as_mut()
            && let Some(value) = data.inner.get_mut("id")
        {
            trace!("Found 'id' attribute, isolating value");
            let isolated = isolate_ids(value);
            if isolated.is_empty() {
                data.inner.remove("id");
                data.order.retain(|key| key.as_ref() != "id");
            } else {
                *value = Cow::Owned(isolated);
            }
        }
    }

    pub fn to_owned(&self) -> AttributeMap<'static> {
        let Some(data) = self.inner.as_ref() else {
            return AttributeMap::default();
        };

        let mut entries = Vec::with_capacity(data.inner.len());
        for (key, value) in data.inner.iter() {
            entries.push((string_to_owned(key), string_to_owned(value)));
        }

        let order = data.order.iter().map(|key| string_to_owned(key)).collect();
        let raw_nul_attributes = data
            .raw_nul_attributes
            .iter()
            .map(|key| string_to_owned(key))
            .collect();

        AttributeMap {
            inner: Some(Box::new(AttributeMapData {
                inner: AttributeEntries { entries },
                order,
                wikidot_ordered: data.wikidot_ordered,
                raw_nul_attributes,
            })),
        }
    }
}

impl<'de, 't> Deserialize<'de> for AttributeMap<'t> {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let map = BTreeMap::<String, String>::deserialize(deserializer)?;
        let mut attributes = AttributeMap::new();

        for (key, value) in map {
            attributes.insert(&key, Cow::Owned(value));
        }

        Ok(attributes)
    }
}

fn interned_attribute_key(attribute: &str) -> Option<&'static str> {
    [
        "alt", "class", "colspan", "dir", "href", "id", "lang", "name", "role",
        "rowspan", "src", "style", "target", "title", "type", "value",
    ]
    .iter()
    .copied()
    .find(|name| attribute.eq_ignore_ascii_case(name))
}

fn normalize_attribute_value<'t>(
    attribute: UniCase<&str>,
    mut value: Cow<'t, str>,
) -> Option<Cow<'t, str>> {
    if BOOLEAN_ATTRIBUTES.contains(&attribute)
        && let Ok(boolean_value) = parse_boolean(&value)
    {
        if boolean_value {
            value = cow!("");
        } else {
            return None;
        }
    }

    if attribute == UniCase::ascii("target") && value.as_ref() == "0" {
        return None;
    }

    if attribute == UniCase::ascii("usemap") {
        value = normalize_usemap(value);
    } else if URL_ATTRIBUTES.contains(&attribute) {
        let url = normalize_href(&value, None).into_owned();
        value = Cow::Owned(url);
    }

    Some(value)
}

fn normalize_usemap(value: Cow<'_, str>) -> Cow<'_, str> {
    if value.len() > 1 && value.starts_with('#') {
        value
    } else {
        cow!("#invalid-url")
    }
}

impl Debug for AttributeMap<'_> {
    #[inline]
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.map().fmt(f)
    }
}

impl<'t> From<BTreeMap<Cow<'t, str>, Cow<'t, str>>> for AttributeMap<'t> {
    fn from(map: BTreeMap<Cow<'t, str>, Cow<'t, str>>) -> AttributeMap<'t> {
        let mut attributes = AttributeMap::new();

        for (key, value) in map {
            attributes.insert(key.as_ref(), value);
        }

        attributes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attribute_map_filters_and_normalizes_arguments() {
        let arguments = hashmap! {
            UniCase::ascii("CHECKED") => cow!("true"),
            UniCase::ascii("DATA-UPPER") => cow!("caps"),
            UniCase::ascii("ArIa-DeSc") => cow!("mixed"),
            UniCase::ascii("disabled") => cow!("false"),
            UniCase::ascii("href") => cow!("javascript:alert(1)"),
            UniCase::ascii("srcset") => cow!("javascript:alert(1) 1x"),
            UniCase::ascii("onclick") => cow!("alert(1)"),
        };

        let map = AttributeMap::from_arguments(&arguments);
        let attributes = map.get();

        assert_eq!(attributes.get("checked").map(Cow::as_ref), Some(""));
        assert_eq!(attributes.get("data-upper").map(Cow::as_ref), Some("caps"));
        assert_eq!(attributes.get("aria-desc").map(Cow::as_ref), Some("mixed"));
        assert_eq!(
            attributes.get("href").map(Cow::as_ref),
            Some("#invalid-url"),
        );
        assert!(!attributes.contains_key("disabled"));
        assert!(!attributes.contains_key("onclick"));
        assert!(!attributes.contains_key("srcset"));
        assert!(format!("{map:?}").contains("checked"));

        for attribute in ["background", "cite", "poster", "src", "usemap"] {
            let arguments = hashmap! {
                UniCase::ascii(attribute) => cow!("javascript:alert(1)"),
            };
            let map = AttributeMap::from_arguments(&arguments);
            assert_eq!(
                map.get().get(attribute).map(Cow::as_ref),
                Some("#invalid-url"),
                "{attribute} should be URL-normalized",
            );
        }

        for value in ["map", "#"] {
            let arguments = hashmap! {
                UniCase::ascii("usemap") => cow!(value),
            };
            let map = AttributeMap::from_arguments(&arguments);
            assert_eq!(
                map.get().get("usemap").map(Cow::as_ref),
                Some("#invalid-url"),
                "usemap should only preserve non-empty hash references",
            );
        }

        let mut inserted = AttributeMap::new();
        assert!(inserted.insert("data-value", cow!("ok")));
        assert!(inserted.insert("DATA-UPPER", cow!("caps")));
        assert!(inserted.insert("aria-label", cow!("label")));
        assert!(inserted.insert("ArIa-DeSc", cow!("mixed")));
        assert!(inserted.insert("HREF", cow!("javascript:alert(1)")));
        assert!(inserted.insert("poster", cow!("javascript:alert(1)")));
        assert!(inserted.insert("usemap", cow!("#map")));
        assert!(inserted.insert("checked", cow!("true")));
        assert!(!inserted.insert("disabled", cow!("false")));
        assert!(!inserted.insert("data-x onclick", cow!("bad")));
        assert!(!inserted.insert("aria-label\"", cow!("bad")));
        assert!(inserted.insert("data-", cow!("value")));
        assert!(!inserted.insert("srcset", cow!("javascript:alert(1) 1x")));
        assert!(!inserted.insert("onclick", cow!("alert(1)")));
        assert_eq!(
            inserted.get().get("data-value").map(Cow::as_ref),
            Some("ok")
        );
        assert_eq!(
            inserted.get().get("data-upper").map(Cow::as_ref),
            Some("caps")
        );
        assert_eq!(inserted.get().get("data-").map(Cow::as_ref), Some("value"));
        assert_eq!(
            inserted.get().get("aria-label").map(Cow::as_ref),
            Some("label")
        );
        assert_eq!(
            inserted.get().get("aria-desc").map(Cow::as_ref),
            Some("mixed")
        );
        assert_eq!(
            inserted.get().get("href").map(Cow::as_ref),
            Some("#invalid-url")
        );
        assert_eq!(
            inserted.get().get("poster").map(Cow::as_ref),
            Some("#invalid-url")
        );
        assert_eq!(inserted.get().get("usemap").map(Cow::as_ref), Some("#map"));

        let mut invalid_usemap = AttributeMap::new();
        assert!(invalid_usemap.insert("usemap", cow!("map")));
        assert_eq!(
            invalid_usemap.get().get("usemap").map(Cow::as_ref),
            Some("#invalid-url")
        );
        assert!(invalid_usemap.insert("usemap", cow!("#")));
        assert_eq!(
            invalid_usemap.get().get("usemap").map(Cow::as_ref),
            Some("#invalid-url")
        );
        assert_eq!(inserted.get().get("checked").map(Cow::as_ref), Some(""));
        assert!(!inserted.get().contains_key("disabled"));
        assert!(!inserted.get().contains_key("srcset"));
    }

    #[test]
    fn attribute_map_sanitizes_deserialized_and_raw_maps() {
        let mut raw = BTreeMap::new();
        raw.insert(cow!("onclick"), cow!("alert(1)"));
        raw.insert(cow!("HREF"), cow!("javascript:alert(1)"));
        raw.insert(cow!("data-safe"), cow!("ok"));
        raw.insert(cow!("disabled"), cow!("false"));

        let map = AttributeMap::from(raw);
        assert!(!map.get().contains_key("onclick"));
        assert!(!map.get().contains_key("disabled"));
        assert_eq!(map.get().get("href").map(Cow::as_ref), Some("#invalid-url"));
        assert_eq!(map.get().get("data-safe").map(Cow::as_ref), Some("ok"));

        let map: AttributeMap<'static> = serde_json::from_str(
            r##"{"onclick":"alert(1)","href":"javascript:alert(1)","usemap":"map","data-safe":"ok"}"##,
        )
        .expect("attribute map should deserialize");

        assert!(!map.get().contains_key("onclick"));
        assert_eq!(map.get().get("href").map(Cow::as_ref), Some("#invalid-url"));
        assert_eq!(
            map.get().get("usemap").map(Cow::as_ref),
            Some("#invalid-url"),
        );
        assert_eq!(map.get().get("data-safe").map(Cow::as_ref), Some("ok"));
    }

    #[test]
    fn attribute_map_accepts_wikidot_data_suffixes_with_underscore_dot_and_colon() {
        let mut raw = BTreeMap::new();
        raw.insert(cow!("data-a_b"), cow!("1"));
        raw.insert(cow!("data-a.b"), cow!("2"));
        raw.insert(cow!("data-a:b"), cow!("3"));
        raw.insert(cow!("data-x onclick"), cow!("alert(1)"));

        let map = AttributeMap::from(raw);
        assert_eq!(map.get().get("data-a_b").map(Cow::as_ref), Some("1"));
        assert_eq!(map.get().get("data-a.b").map(Cow::as_ref), Some("2"));
        assert_eq!(map.get().get("data-a:b").map(Cow::as_ref), Some("3"));
        assert!(!map.get().contains_key("data-x onclick"));
    }

    #[test]
    fn wikidot_empty_data_attribute_is_not_effectively_empty() {
        let mut standard_empty = AttributeMap::new();
        for key in ["class", "id", "style", "role", "type"] {
            standard_empty.insert(key, cow!(""));
        }
        assert!(standard_empty.is_effectively_empty());

        let mut data_empty = AttributeMap::new();
        data_empty.insert("data-ok", cow!(""));
        assert!(!data_empty.is_effectively_empty());
    }

    #[cfg(feature = "html")]
    #[test]
    fn wikidot_zero_standard_attributes_drop_while_data_and_href_survive() {
        use crate::data::PageInfo;
        use crate::layout::Layout;
        use crate::render::Render;
        use crate::render::html::HtmlRender;
        use crate::settings::WikitextMode;

        let render_wikidot = |input: &str| {
            let mut text = input.to_owned();
            crate::preprocess_for_layout(&mut text, Layout::Wikidot);
            let tokens = crate::tokenize(&text);
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let page_info = PageInfo::dummy();
            let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        assert_eq!(
            render_wikidot(
                "[[div id=\"0\" class=\"0\" style=\"0\" role=\"0\" type=\"0\" data-x=\"0\"]]\nd0\n[[/div]]"
            ),
            "<div data-x=\"0\"><p>d0</p></div>",
        );
        assert_eq!(
            render_wikidot(
                "[[span id=\"0\" class=\"0\" style=\"0\" role=\"0\" type=\"0\" data-x=\"0\"]]s0[[/span]]"
            ),
            "<p><span data-x=\"0\">s0</span></p>",
        );
        assert_eq!(
            render_wikidot(
                "[[a href=\"0\" id=\"0\" class=\"0\" style=\"0\" role=\"0\" type=\"0\" target=\"0\" data-x=\"0\"]]a0[[/a]]"
            ),
            "<p><a data-x=\"0\" href=\"0\">a0</a></p>",
        );
        assert_eq!(
            render_wikidot(
                "[[ul id=\"0\" class=\"0\" style=\"0\" role=\"0\" type=\"0\" data-x=\"0\"]]\n[[li id=\"0\" class=\"0\" style=\"0\" role=\"0\" type=\"0\" data-x=\"0\"]]l0[[/li]]\n[[/ul]]"
            ),
            "<ul data-x=\"0\">\n<li data-x=\"0\">l0</li>\n</ul><br />\n",
        );
        assert_eq!(
            render_wikidot(
                "[[table id=\"0\" class=\"0\" style=\"0\" role=\"0\" type=\"0\" data-x=\"0\"]]\n[[row id=\"0\" class=\"0\" style=\"0\" data-x=\"0\"]]\n[[cell id=\"0\" class=\"0\" style=\"0\" data-x=\"0\"]]c0[[/cell]]\n[[/row]]\n[[/table]]"
            ),
            "<table data-x=\"0\">\n<tr data-x=\"0\">\n<td data-x=\"0\">c0</td>\n</tr>\n</table>",
        );
        assert_eq!(render_wikidot("[[div id=\"0\"]]\n[[/div]]"), "");
        assert_eq!(
            render_wikidot("[[a href=\"*https://example.com\" target=\"0\"]]x[[/a]]"),
            "<p><a href=\"https://example.com\" target=\"_blank\">x</a></p>",
        );
        assert_eq!(
            render_wikidot(
                "[[div id=\"00\" class=\"1\" style=\"color:red\" role=\"note\" type=\"a\" data-x=\"0\"]]\nok\n[[/div]]"
            ),
            "<div id=\"u-00\" class=\"1\" style=\"color:red\" role=\"note\" type=\"a\" data-x=\"0\"><p>ok</p></div>",
        );
    }
}

#[cfg(test)]
mod targeted_edge_tests {
    use super::*;

    #[test]
    fn attribute_upsert_handles_uppercase_keys_and_raw_nul_duplicates() {
        let mut map = AttributeMap::new();
        assert!(map.insert("data-mixed", cow!("first")));
        assert!(map.insert("DATA-MIXED", cow!("second")));
        assert_eq!(map.get().get("data-mixed").map(Cow::as_ref), Some("second"),);
        assert_eq!(map.get().len(), 1);

        map.mark_attribute_raw_nul("data-mixed");
        map.mark_attribute_raw_nul("DATA-MIXED");
        assert!(map.attribute_has_raw_nul("data-mixed"));
        assert_eq!(
            map.inner.as_ref().map(|data| data.raw_nul_attributes.len()),
            Some(1)
        );
    }

    #[test]
    fn attribute_entries_and_empty_map_cover_api_and_serde() {
        let empty = AttributeMap::new();
        assert!(empty.get().is_empty());
        assert_eq!(empty.get().len(), 0);
        assert_eq!(empty.get().iter().size_hint(), (0, Some(0)));
        assert_eq!(empty.get().keys().count(), 0);
        assert_eq!(empty.get().values().count(), 0);
        assert_eq!(format!("{:?}", empty.get()), "{}");
        assert!(empty.ordered_entries_wikidot().is_empty());
        assert_eq!(empty.ordered_keys().count(), 0);
        assert!(!empty.wikidot_ordered());
        assert!(!empty.attribute_has_raw_nul("data-x"));
        assert_eq!(empty.to_owned(), empty);
        assert_eq!(serde_json::to_string(&empty).unwrap(), "{}");
        let mut empty_mut = empty.clone();
        assert_eq!(empty_mut.remove("id"), None);
        empty_mut.set_wikidot_ordered(false);
        empty_mut.drop_wikidot_falsy_zero_attributes(
            &WikitextSettings::from_mode(
                crate::settings::WikitextMode::Page,
                crate::layout::Layout::Wikidot,
            ),
        );

        let mut map = AttributeMap::new();
        map.set_wikidot_ordered(true);
        assert!(map.wikidot_ordered());
        map.set_wikidot_ordered(false);
        assert!(!map.wikidot_ordered());
        assert!(map.insert("id", cow!("one")));
        assert!(map.insert("data-z", cow!("last")));
        assert!(map.insert("data-a", cow!("first")));
        assert_eq!(map.get().len(), 3);
        assert!(!map.get().is_empty());
        assert_eq!(map.get().iter().size_hint(), (3, Some(3)));
        let keys: Vec<&str> = map.get().keys().map(Cow::as_ref).collect();
        assert_eq!(keys, vec!["data-a", "data-z", "id"]);
        let values: Vec<&str> = map.get().values().map(Cow::as_ref).collect();
        assert_eq!(values, vec!["first", "last", "one"]);
        assert_eq!(map.remove("data-z").as_deref(), Some("last"));
        assert_eq!(map.get().len(), 2);
        assert_eq!(
            serde_json::to_string(&map).unwrap(),
            r#"{"data-a":"first","id":"one"}"#
        );
        let cloned = map.to_owned();
        assert_eq!(cloned, map);
        let mut singleton = AttributeMap::new();
        assert!(singleton.insert("id", cow!("a")));
        assert!(singleton.insert("class", cow!("b")));
        assert_eq!(
            singleton
                .ordered_entries_wikidot()
                .into_iter()
                .map(|(k, _)| k.as_ref())
                .collect::<Vec<_>>(),
            vec!["id", "class"]
        );
    }

    #[test]
    fn wikidot_ordering_keeps_first_insertion_ordinal_after_reinsert() {
        let mut map = AttributeMap::new();
        assert!(map.insert("data-b", cow!("1")));
        assert!(map.insert("data-a", cow!("2")));
        assert!(map.insert("id", cow!("x")));
        map.remove("data-b");
        assert!(map.insert("data-b", cow!("3")));

        // `id` wins on rank; the two `data-` keys keep their first
        // insertion order even though `data-b` was inserted again last,
        // matching the `position` scan this ordering used before.
        let keys: Vec<&str> = map
            .ordered_entries_wikidot()
            .into_iter()
            .map(|(key, _)| key.as_ref())
            .collect();
        assert_eq!(keys, vec!["id", "data-b", "data-a"]);
    }

    #[test]
    fn wikidot_ordering_falls_back_to_key_order_for_unindexed_entries() {
        let mut map = AttributeMap::new();
        map.insert_wikidot_iframe_attribute("zeta", cow!("1"));
        map.insert_wikidot_iframe_attribute("alpha", cow!("2"));
        let keys: Vec<&str> = map
            .ordered_entries_wikidot()
            .into_iter()
            .map(|(key, _)| key.as_ref())
            .collect();
        assert_eq!(keys, vec!["alpha", "zeta"]);
    }
}
