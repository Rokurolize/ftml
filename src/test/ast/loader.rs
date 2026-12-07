/*
 * test/ast/loader.rs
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

use super::{Test, TestUniverse};
use crate::tree::{BibliographyList, SyntaxTree};
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

fn read_text_file(path: &Path) -> String {
    let mut contents = match fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) => {
            panic!("Unable to read file '{}': {}", path.display(), error)
        }
    };

    process_newlines(&mut contents);

    if contents.ends_with('\n') {
        contents.pop();
    }

    contents
}

fn read_json<T: DeserializeOwned>(path: &Path) -> T {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            panic!("Unable to read file '{}': {}", path.display(), error)
        }
    };

    match serde_json::from_slice(&bytes) {
        Ok(object) => object,
        Err(error) => {
            panic!("Unable to parse JSON file '{}': {}", path.display(), error);
        }
    }
}

fn convert_os_string(s: OsString) -> String {
    match s.into_string() {
        Ok(s) => s,
        Err(s) => panic!("Unable to convert OsString: {}", s.display()),
    }
}

#[cfg(not(target_os = "windows"))]
fn process_newlines(_: &mut String) {}

#[cfg(target_os = "windows")]
fn process_newlines(text: &mut String) {
    while let Some(idx) = text.find("\r\n") {
        let range = idx..idx + 2;
        text.replace_range(range, "\n");
    }
}

impl TestUniverse {
    #[inline]
    pub fn load(test_dir: &Path) -> Self {
        Self::load_inner(test_dir, false)
    }

    #[inline]
    #[cold]
    pub fn load_permissive(test_dir: &Path) -> Self {
        Self::load_inner(test_dir, true)
    }

    fn load_inner(test_dir: &Path, permissive: bool) -> Self {
        let mut entries = Vec::new();

        for entry in fs::read_dir(test_dir).expect("Unable to read dir") {
            let entry = entry.expect("Unable to read dir entry");
            let file_type = entry
                .file_type()
                .expect("Unable to get dir entry file type");
            let path = entry.path();
            let test_group = convert_os_string(entry.file_name());

            if file_type.is_dir() {
                Self::collect_group(&mut entries, &test_group, &path);
            } else if Self::ignore_test_file(&path) {
                continue;
            } else {
                panic!("Unexpected file! {}", path.display());
            }
        }

        if entries.is_empty() {
            return TestUniverse {
                tests: BTreeMap::new(),
            };
        }

        const GRAB_SIZE: usize = 32;
        let worker_count = std::thread::available_parallelism()
            .map(|value| value.get())
            .unwrap_or(1)
            .min(entries.len());
        let chunk_count = entries.len().div_ceil(GRAB_SIZE);
        let next = AtomicUsize::new(0);
        let loaded: Vec<Vec<(String, Test)>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..worker_count)
                .map(|_| {
                    std::thread::Builder::new()
                        .name("ast-loader-worker".to_owned())
                        .stack_size(crate::parsing::DEEP_PARSE_STACK_BYTES)
                        .spawn_scoped(scope, || {
                            let mut local = Vec::new();
                            loop {
                                let index = next.fetch_add(1, Ordering::Relaxed);
                                if index >= chunk_count {
                                    break;
                                }
                                let start = index * GRAB_SIZE;
                                let end = (start + GRAB_SIZE).min(entries.len());
                                for (name, path) in &entries[start..end] {
                                    let test = if permissive {
                                        Test::load_permissive(name.clone(), path)
                                    } else {
                                        Test::load(name.clone(), path)
                                    };
                                    local.push((name.clone(), test));
                                }
                            }
                            local
                        })
                        .expect("unable to start AST loader worker")
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("AST loader worker panicked"))
                .collect()
        });

        let mut tests = BTreeMap::new();
        for chunk in loaded {
            for (name, test) in chunk {
                tests.insert(name, test);
            }
        }

        TestUniverse { tests }
    }

    fn collect_group(
        entries: &mut Vec<(String, PathBuf)>,
        test_group: &str,
        test_dir: &Path,
    ) {
        for entry in fs::read_dir(test_dir).expect("Unable to read dir") {
            let entry = entry.expect("Unable to read dir entry");
            let file_type = entry
                .file_type()
                .expect("Unable to get dir entry file type");
            let path = entry.path();

            if !file_type.is_dir() {
                panic!("Found a non-directory test path: {}", path.display());
            }

            let mut name = convert_os_string(entry.file_name());
            name.insert(0, '/');
            name.insert_str(0, test_group);
            entries.push((name, path));
        }
    }

    fn ignore_test_file(path: &Path) -> bool {
        const IGNORE_FILENAMES: [&str; 2] = [".gitignore", ".gitattributes"];

        let filename = path.file_name();
        for ignore_filename in &IGNORE_FILENAMES {
            if filename == Some(OsStr::new(ignore_filename)) {
                return true;
            }
        }

        false
    }
}

impl Test {
    #[inline]
    pub fn load(name: String, test_dir: &Path) -> Self {
        Self::load_inner(name, test_dir, false)
    }

    #[inline]
    #[cold]
    pub fn load_permissive(name: String, test_dir: &Path) -> Self {
        Self::load_inner(name, test_dir, true)
    }

    fn load_inner(name: String, test_dir: &Path, permissive: bool) -> Self {
        let mut input = None;
        let mut tree = None;
        let mut errors = None;
        let mut wikidot_output = None;
        let mut html_output = None;
        let mut text_output = None;
        let mut locale = None;

        for entry in fs::read_dir(test_dir).expect("Unable to read dir") {
            let entry = entry.expect("Unable to read dir entry");
            let path = entry.path();
            let filename = path
                .file_name()
                .expect("No basename from read_dir path")
                .to_str()
                .expect("Encountered non-UTF-8 path");

            if permissive
                && entry
                    .metadata()
                    .expect("Unable to get dir entry metadata")
                    .len()
                    == 0
            {
                fn empty_syntax_tree() -> SyntaxTree<'static> {
                    SyntaxTree {
                        elements: Vec::new(),
                        table_of_contents: Vec::new(),
                        html_blocks: Vec::new(),
                        code_blocks: Vec::new(),
                        footnotes: Vec::new(),
                        footnote_groups: Vec::new(),
                        needs_footnote_block: true,
                        needs_group_footnote_blocks: Vec::new(),
                        bibliographies: BibliographyList::new(),
                        wikitext_len: 0,
                    }
                }

                match filename {
                    "input.ftml" => panic!(
                        "Empty wikitext inputs are not allowed!\nThe whole point of an AST test is to test it against some input, so please fill this out before attempting to update test outputs!"
                    ),
                    "tree.json" => tree = Some(empty_syntax_tree()),
                    "errors.json" => errors = Some(Vec::new()),
                    "wikidot.html" => wikidot_output = Some(String::new()),
                    "output.html" => html_output = Some(String::new()),
                    "output.txt" => text_output = Some(String::new()),
                    "locale.txt" => locale = Some(String::new()),
                    _ => panic!("Unexpected empty file: {}", entry.path().display()),
                }

                continue;
            }

            match filename {
                "input.ftml" => input = Some(read_text_file(&path)),
                "tree.json" => tree = Some(read_json(&path)),
                "errors.json" => errors = Some(read_json(&path)),
                "wikidot.html" => wikidot_output = Some(read_text_file(&path)),
                "output.html" => html_output = Some(read_text_file(&path)),
                "output.txt" => text_output = Some(read_text_file(&path)),
                "locale.txt" => locale = Some(read_text_file(&path)),
                _ => panic!("Unexpected file in AST test: {}", entry.path().display()),
            }
        }

        let input = match input {
            Some(input) => input,
            None => panic!("No wikitext file (input.ftml) found for test '{name}'!"),
        };

        if errors.is_some() {
            assert!(
                tree.is_some(),
                "No syntax tree file (tree.json) found for test '{name}' with errors.json",
            );
        }

        let test = Test {
            name,
            input,
            tree,
            errors,
            wikidot_output,
            html_output,
            text_output,
            locale,
        };

        assert!(
            test.has_something_to_do(),
            "Test '{}' has nothing to do! Add at least one expected output file",
            test.name,
        );

        test
    }

    #[inline]
    pub fn has_something_to_do(&self) -> bool {
        self.tree.is_some()
            || self.errors.is_some()
            || self.wikidot_output.is_some()
            || self.html_output.is_some()
            || self.text_output.is_some()
    }
}
