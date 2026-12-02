/*
 * test/conf_names.rs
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

use std::collections::{BTreeMap, BTreeSet};

fn normalize(name: &str) -> String {
    name.replace('-', "").to_lowercase()
}

fn conf_names(
    file: &str,
    always_include_key: bool,
) -> BTreeMap<String, BTreeSet<String>> {
    let path = format!("{}/conf/{file}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).expect("conf file readable");

    let mut entries: BTreeMap<String, (BTreeSet<String>, bool)> = BTreeMap::new();
    let mut current = None;

    for line in text.lines().map(str::trim) {
        if let Some(header) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            current = (!header.contains('.')).then(|| {
                entries.entry(header.to_owned()).or_default();
                header.to_owned()
            });
        } else if let Some(entry) = current.as_ref().and_then(|key| entries.get_mut(key))
        {
            if let Some(list) = line.strip_prefix("aliases") {
                let list = list.split('#').next().unwrap_or("");
                entry
                    .0
                    .extend(list.split('"').skip(1).step_by(2).map(normalize));
            } else if line.starts_with("exclude-name") {
                entry.1 = true;
            }
        }
    }

    entries
        .into_iter()
        .map(|(key, (mut names, excluded))| {
            if always_include_key || !excluded {
                names.insert(normalize(&key));
            }
            (normalize(&key), names)
        })
        .collect()
}

pub(crate) fn assert_rules_match_conf(
    file: &str,
    name_prefix: &str,
    always_include_key: bool,
    known_missing: &[&str],
    rules: impl Iterator<Item = (&'static str, &'static [&'static str])>,
) {
    let conf = conf_names(file, always_include_key);
    let rules: BTreeMap<String, BTreeSet<String>> = rules
        .map(|(name, accepts)| {
            let key =
                normalize(name.strip_prefix(name_prefix).expect("rule name prefix"));
            (key, accepts.iter().map(|n| normalize(n)).collect())
        })
        .collect();

    for name in known_missing {
        assert!(
            !conf.contains_key(&normalize(name)),
            "{name} is now in conf/{file}; remove it from the known-missing list",
        );
    }

    let known: BTreeSet<String> = known_missing.iter().map(|n| normalize(n)).collect();
    let rule_keys: BTreeSet<_> = rules.keys().filter(|k| !known.contains(*k)).collect();
    let conf_keys: BTreeSet<_> = conf.keys().collect();
    assert_eq!(
        rule_keys, conf_keys,
        "rule registry and conf/{file} list different entries"
    );

    for key in conf_keys {
        assert_eq!(
            rules[key], conf[key],
            "accepted names differ for {key} in conf/{file}"
        );
    }
}

fn conf_bool(line: &str, key: &str) -> Option<bool> {
    let (_, value) = line.strip_prefix(key)?.split_once('=')?;
    value.split('#').next()?.trim().parse().ok()
}

fn conf_block_flags(file: &str) -> BTreeMap<String, (bool, bool, bool)> {
    let path = format!("{}/conf/{file}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).expect("conf file readable");

    let mut entries = BTreeMap::new();
    let mut current = None;

    for line in text.lines().map(str::trim) {
        if let Some(header) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            current = (!header.contains('.')).then(|| {
                entries
                    .entry(header.to_owned())
                    .or_insert((false, false, false));
                header.to_owned()
            });
        } else if let Some(entry) = current.as_ref().and_then(|key| entries.get_mut(key))
        {
            if let Some(value) = conf_bool(line, "accepts-star") {
                entry.0 = value;
            } else if let Some(value) = conf_bool(line, "accepts-score") {
                entry.1 = value;
            } else if let Some(value) = conf_bool(line, "accepts-newlines") {
                entry.2 = value;
            }
        }
    }

    entries
        .into_iter()
        .map(|(key, flags)| (normalize(&key), flags))
        .collect()
}

pub(crate) fn assert_block_flags_match_conf(
    file: &str,
    name_prefix: &str,
    known_missing: &[&str],
    rules: impl Iterator<Item = (&'static str, bool, bool, bool)>,
) {
    let conf = conf_block_flags(file);
    let rules: BTreeMap<String, (bool, bool, bool)> = rules
        .map(|(name, star, score, newlines)| {
            let key =
                normalize(name.strip_prefix(name_prefix).expect("rule name prefix"));
            (key, (star, score, newlines))
        })
        .collect();

    for name in known_missing {
        assert!(
            !conf.contains_key(&normalize(name)),
            "{name} is now in conf/{file}; remove it from the known-missing list",
        );
    }

    let known: BTreeSet<String> = known_missing.iter().map(|n| normalize(n)).collect();
    let rule_keys: BTreeSet<_> = rules.keys().filter(|k| !known.contains(*k)).collect();
    let conf_keys: BTreeSet<_> = conf.keys().collect();
    assert_eq!(
        rule_keys, conf_keys,
        "rule registry and conf/{file} list different entries"
    );

    for key in conf_keys {
        assert_eq!(
            rules[key], conf[key],
            "star, score, or newline flags differ for {key} in conf/{file}"
        );
    }
}
