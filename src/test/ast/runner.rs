/*
 * test/ast/runner.rs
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

use super::{Test, TestResult, TestStats, TestUniverse};
use crate::data::{PageInfo, ScoreValue};
use crate::layout::Layout;
use crate::render::Render;
#[cfg(feature = "html")]
use crate::render::html::HtmlRender;
use crate::render::text::TextRender;
use crate::settings::{WikitextMode, WikitextSettings};
use crate::test::includer::TestIncluder;
use std::borrow::Cow;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

macro_rules! cow {
    ($value:expr $(,)?) => {
        Cow::Borrowed(&$value)
    };
}

static WIKIJUMP_PAGE_SETTINGS: LazyLock<WikitextSettings> =
    LazyLock::new(|| WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump));
static WIKIDOT_PAGE_SETTINGS: LazyLock<WikitextSettings> =
    LazyLock::new(|| WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot));

impl TestUniverse {
    pub fn run(&self, skip_tests: &[String], only_tests: &[String]) -> TestStats {
        let applicable: Vec<&Test> = self
            .tests
            .values()
            .filter(|test| only_tests.is_empty() || test_applies(&test.name, only_tests))
            .collect();

        if applicable.is_empty() {
            return TestStats::new();
        }

        let worker_count = std::thread::available_parallelism()
            .map(|value| value.get())
            .unwrap_or(1)
            .min(applicable.len());
        const GRAB_SIZE: usize = 16;
        let chunk_count = applicable.len().div_ceil(GRAB_SIZE);
        let next = std::sync::atomic::AtomicUsize::new(0);
        let results: Vec<Vec<TestResult>> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..worker_count)
                .map(|_| {
                    std::thread::Builder::new()
                        .name("ast-fixture-worker".to_owned())
                        .stack_size(crate::parsing::DEEP_PARSE_STACK_BYTES)
                        .spawn_scoped(scope, || {
                            let mut local = Vec::new();
                            loop {
                                let index = next
                                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                if index >= chunk_count {
                                    break;
                                }
                                let start = index * GRAB_SIZE;
                                let end = (start + GRAB_SIZE).min(applicable.len());
                                for test in &applicable[start..end] {
                                    local.push(if test_applies(&test.name, skip_tests) {
                                        TestResult::Skip
                                    } else {
                                        test.run()
                                    });
                                }
                            }
                            local
                        })
                        .expect("unable to start AST fixture worker")
                })
                .collect();
            handles
                .into_iter()
                .map(|handle| handle.join().expect("AST fixture worker panicked"))
                .collect()
        });

        let mut stats = TestStats::new();
        for chunk in results {
            for result in chunk {
                stats.add(result);
            }
        }
        stats
    }

    pub fn update(&self, test_dir: &Path, skip_tests: &[String], only_tests: &[String]) {
        let mut path = PathBuf::from(test_dir);
        for (test_name, test) in &self.tests {
            if (only_tests.is_empty() || test_applies(test_name, only_tests))
                && !test_applies(test_name, skip_tests)
            {
                path.push(test_name);
                test.update(&path);
                path.pop();
                path.pop();
            }
        }
    }
}

impl Test {
    fn page_info(&self) -> PageInfo<'_> {
        let (group, unit) = self.name.split_once('/').expect("Invalid test name");

        PageInfo {
            page: Cow::Owned(format!("page-{group}-{unit}")),
            category: Some(cow!("test")),
            site: cow!("ast-test"),
            title: Cow::Owned(format!("Test {}", self.name)),
            alt_title: None,
            score: ScoreValue::Integer(10),
            tags: vec![cow!("fruit"), cow!("component")],
            language: match self.locale.as_deref() {
                Some(locale) => cow!(locale),
                None => cow!("default"),
            },
        }
    }

    pub fn run(&self) -> TestResult {
        println!("+ {}", self.name);

        let page_info = self.page_info();
        let parse_settings = &*WIKIJUMP_PAGE_SETTINGS;

        let (mut text, _pages) =
            crate::include(&self.input, parse_settings, TestIncluder, || unreachable!())
                .unwrap_or_else(|x| match x {});

        crate::preprocess(&mut text);
        let tokens = crate::tokenize(&text);
        let result = crate::parse(&tokens, &page_info, parse_settings);
        let (tree, actual_errors) = result.into();

        let mut result = TestResult::Pass;

        if let Some(expected_tree) = &self.tree {
            let actual_tree = &tree;
            let expected_json = json(expected_tree);
            let actual_json = json(actual_tree);
            if expected_json != actual_json {
                result = TestResult::Fail;
                eprintln!("AST did not match:");
                eprintln!("Expected: {}", expected_json);
                eprintln!("Actual:   {}", actual_json);
            }
        }

        let expected_errors = match self.errors {
            Some(ref errors) => errors.as_slice(),
            None => &[],
        };
        if actual_errors != expected_errors {
            result = TestResult::Fail;
            eprintln!("Parse errors did not match:");
            eprintln!("Expected: {}", json(&expected_errors));
            eprintln!("Actual:   {}", json(&actual_errors));
        }

        #[cfg(feature = "html")]
        if let Some(expected_html) = &self.wikidot_output {
            let settings = &*WIKIDOT_PAGE_SETTINGS;
            let (mut wikidot_text, _pages) =
                crate::include(&self.input, settings, TestIncluder, || unreachable!())
                    .unwrap_or_else(|x| match x {});
            crate::preprocess_for_layout(&mut wikidot_text, settings.layout);
            let wikidot_tokens = crate::tokenize(&wikidot_text);
            let (wikidot_tree, _) =
                crate::parse(&wikidot_tokens, &page_info, settings).into();
            let actual_output = HtmlRender.render(&wikidot_tree, &page_info, settings);
            if actual_output.body != *expected_html {
                result = TestResult::Fail;
                eprintln!("Wikidot HTML did not match:");
                eprintln!("Expected: {:?}", expected_html);
                eprintln!("Actual:   {:?}", actual_output.body);
            }
        }

        #[cfg(feature = "html")]
        if let Some(expected_html) = &self.html_output {
            let settings = &*WIKIJUMP_PAGE_SETTINGS;
            let actual_output = HtmlRender.render(&tree, &page_info, settings);
            let expected_html = harden_expected_new_tab_links(expected_html);
            if !cfg!(feature = "mathml") && wikijump_html_requires_mathml(&expected_html)
            {
                eprintln!(
                    "Skipping Wikijump HTML comparison for {}: fixture output requires the mathml feature",
                    self.name,
                );
            } else if actual_output.body != expected_html {
                result = TestResult::Fail;
                eprintln!("Wikijump HTML did not match:");
                eprintln!("Expected: {:?}", expected_html);
                eprintln!("Actual:   {:?}", actual_output.body);
            }
        }

        if let Some(expected_text) = &self.text_output {
            let settings = &*WIKIJUMP_PAGE_SETTINGS;
            let actual_text = TextRender.render(&tree, &page_info, settings);
            if &actual_text != expected_text {
                result = TestResult::Fail;
                eprintln!("Text output did not match:");
                eprintln!("Expected: {}", expected_text);
                eprintln!("Actual:   {}", actual_text);
            }
        }

        result
    }

    pub fn update(&self, directory: &Path) {
        println!("+ {}", self.name);

        let page_info = self.page_info();
        let parse_settings = &*WIKIJUMP_PAGE_SETTINGS;
        let mut path = PathBuf::from(directory);

        let (mut text, _pages) =
            crate::include(&self.input, parse_settings, TestIncluder, || unreachable!())
                .unwrap_or_else(|x| match x {});

        crate::preprocess(&mut text);
        let tokens = crate::tokenize(&text);
        let result = crate::parse(&tokens, &page_info, parse_settings);
        let (tree, errors) = result.into();

        macro_rules! update {
            ($write_func:ident, $object:expr, $filename:expr $(,)?) => {{
                println!("= {}/{}", self.name, $filename);
                path.push($filename);
                $write_func(&path, &$object);
                path.pop();
            }};
        }

        if let Some(expected_tree) = &self.tree {
            let actual_tree = &tree;
            if json(actual_tree) != json(expected_tree) {
                update!(write_json, actual_tree, "tree.json");
            }
        }

        if !errors.is_empty() {
            path.push("errors.json");
            let errors_file_exists = fs::exists(&path).ok().unwrap_or(false);
            if !errors_file_exists {
                panic!(
                    "Parser errors produced for test '{}', but no errors.json file: {}",
                    self.name,
                    json(&errors),
                );
            }
            path.pop();
        }

        let expected_errors = match self.errors {
            Some(ref errors) => errors.as_slice(),
            None => &[],
        };
        if errors != expected_errors {
            update!(write_json, errors, "errors.json");
        }

        #[cfg(feature = "html")]
        if let Some(expected_html) = &self.wikidot_output {
            let settings = &*WIKIDOT_PAGE_SETTINGS;
            let (mut wikidot_text, _pages) =
                crate::include(&self.input, settings, TestIncluder, || unreachable!())
                    .unwrap_or_else(|x| match x {});
            crate::preprocess_for_layout(&mut wikidot_text, settings.layout);
            let wikidot_tokens = crate::tokenize(&wikidot_text);
            let (wikidot_tree, _) =
                crate::parse(&wikidot_tokens, &page_info, settings).into();
            let html_output = HtmlRender.render(&wikidot_tree, &page_info, settings);
            if &html_output.body != expected_html {
                update!(write_text, html_output.body, "wikidot.html");
            }
        }

        #[cfg(feature = "html")]
        if let Some(expected_html) = &self.html_output {
            let settings = &*WIKIJUMP_PAGE_SETTINGS;
            let html_output = HtmlRender.render(&tree, &page_info, settings);
            if &html_output.body != expected_html {
                update!(write_text, html_output.body, "output.html");
            }
        }

        if let Some(expected_text) = &self.text_output {
            let settings = &*WIKIJUMP_PAGE_SETTINGS;
            let actual_text = TextRender.render(&tree, &page_info, settings);
            if &actual_text != expected_text {
                update!(write_text, actual_text, "output.txt");
            }
        }
    }
}

fn test_applies(test_name: &str, patterns: &[String]) -> bool {
    for pattern in patterns {
        if pattern == test_name {
            return true;
        }

        if pattern.ends_with('/') && test_name.starts_with(pattern.as_str()) {
            return true;
        }
    }

    false
}

fn wikijump_html_requires_mathml(html: &str) -> bool {
    html.contains("<wj-math-ml")
        || html.contains("</code><span class=\"wj-error-inline\">")
        || html.contains("</code><span class=\"wj-error-block\">")
}

fn harden_expected_new_tab_links(html: &str) -> Cow<'_, str> {
    const TARGET: &str = r#"target="_blank""#;
    const REL: &str = r#" rel="noopener noreferrer""#;

    let Some(first) = html.find(TARGET) else {
        return Cow::Borrowed(html);
    };

    let mut output = String::with_capacity(html.len() + REL.len());
    output.push_str(&html[..first]);
    let mut remaining = &html[first..];

    while let Some(index) = remaining.find(TARGET) {
        output.push_str(&remaining[..index + TARGET.len()]);
        remaining = &remaining[index + TARGET.len()..];
        if !remaining.starts_with(REL) {
            output.push_str(REL);
        }
    }
    output.push_str(remaining);
    Cow::Owned(output)
}

#[test]
fn wikijump_html_mathml_detection() {
    assert!(wikijump_html_requires_mathml(
        r#"<wj-math-ml class="wj-math-ml"><math><mi>x</mi></math></wj-math-ml>"#,
    ));
    assert!(wikijump_html_requires_mathml(
        r#"<code class="wj-math-source">x</code><span class="wj-error-inline">error</span>"#,
    ));
    assert!(wikijump_html_requires_mathml(
        r#"<code class="wj-math-source">x</code><span class="wj-error-block">error</span>"#,
    ));
    assert!(!wikijump_html_requires_mathml(
        r#"<p><code class="wj-math-source">x</code></p>"#,
    ));
    assert!(!wikijump_html_requires_mathml("<p>&lt;wj-math-ml&gt;</p>",));
}

#[test]
fn ast_fixtures_require_new_tab_link_isolation() {
    assert_eq!(
        harden_expected_new_tab_links(
            r#"<a target="_blank">A</a><a target="_blank" rel="noopener noreferrer">B</a>"#,
        ),
        r#"<a target="_blank" rel="noopener noreferrer">A</a><a target="_blank" rel="noopener noreferrer">B</a>"#,
    );
}

fn json_writer<T, W>(object: &T, writer: W)
where
    T: serde::Serialize,
    W: Write,
{
    use serde_json::ser::{PrettyFormatter, Serializer};

    let fmt = PrettyFormatter::with_indent(b"    ");
    let mut ser = Serializer::with_formatter(writer, fmt);
    object
        .serialize(&mut ser)
        .expect("JSON serialization failed");
}

fn json<T>(object: &T) -> String
where
    T: serde::Serialize,
{
    let mut buffer = Vec::with_capacity(256);
    json_writer(object, &mut buffer);
    String::from_utf8(buffer).expect("JSON was not valid UTF-8")
}

fn write_json<T>(path: &Path, object: &T)
where
    T: serde::Serialize,
{
    let mut file = File::create(path).expect("Unable to create file");
    json_writer(object, &mut file);

    file.write_all(b"\n")
        .expect("Unable to write final newline to file");
}

fn write_text(path: &Path, contents: &str) {
    let mut file = File::create(path).expect("Unable to create file");

    file.write_all(contents.as_bytes())
        .expect("Unable to write bytes");

    file.write_all(b"\n")
        .expect("Unable to write final newline to file");
}
