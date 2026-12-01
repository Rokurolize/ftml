/*
 * block_end_closers.rs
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

use crate::data::PageInfo;
use crate::layout::Layout;
use crate::settings::{WikitextMode, WikitextSettings};
use serde_json::Value;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

const SENTINEL: &str = "ZZTAILZZ";

struct Block {
    name: &'static str,
    opener: &'static str,
    closer: &'static str,
    tag: Option<&'static str>,
}

const BLOCKS: &[Block] = &[
    Block {
        name: "code",
        opener: "[[code]]",
        closer: "[[/code]]",
        tag: Some("code"),
    },
    Block {
        name: "math",
        opener: "[[math]]",
        closer: "[[/math]]",
        tag: Some("math"),
    },
    Block {
        name: "footnote",
        opener: "[[footnote]]",
        closer: "[[/footnote]]",
        tag: None,
    },
    Block {
        name: "bibliography",
        opener: "[[bibliography]]",
        closer: "[[/bibliography]]",
        tag: Some("bibliography-block"),
    },
    Block {
        name: "collapsible",
        opener: "[[collapsible show=\"s\" hide=\"h\"]]",
        closer: "[[/collapsible]]",
        tag: Some("collapsible"),
    },
];

const CONTEXTS: &[(&str, &str, &str)] = &[
    ("top", "", ""),
    ("div", "[[div]]\n", "\n[[/div]]"),
    (
        "collapsible",
        "[[collapsible show=\"o\" hide=\"c\"]]\n",
        "\n[[/collapsible]]",
    ),
    ("footnote", "[[footnote]]\n", "\n[[/footnote]]"),
];

const BIBLIOGRAPHY_BODIES: &[&str] = &[": a : text", ": a : x\n: b : y", ": a : **b**"];

const BODIES: &[&str] = &["", "x", "x\ny", "[[/cod", "**b**", "a ]] b", "x\n\ny"];
const BLANKS: &[&str] = &["", " ", "\t", "  ", " \t", "\t "];
const LINE_ENDINGS: &[&str] = &["\n", "\r\n", "\n\n"];

fn ancestors_of_sentinel(
    value: &Value,
    path: &mut Vec<String>,
    out: &mut Vec<Vec<String>>,
) {
    match value {
        Value::String(text) if text.contains(SENTINEL) => out.push(path.clone()),
        Value::Array(items) => {
            for item in items {
                ancestors_of_sentinel(item, path, out);
            }
        }
        Value::Object(map) => {
            let tag = map
                .get("element")
                .and_then(Value::as_str)
                .map(str::to_owned);
            if let Some(tag) = &tag {
                path.push(tag.clone());
            }
            for (key, item) in map {
                ancestors_of_sentinel(item, path, out);
                let _ = key;
            }
            if tag.is_some() {
                path.pop();
            }
        }
        _ => {}
    }
}

fn count_tag(value: &Value, tag: &str) -> usize {
    match value {
        Value::Array(items) => items.iter().map(|item| count_tag(item, tag)).sum(),
        Value::Object(map) => {
            let own =
                usize::from(map.get("element").and_then(Value::as_str) == Some(tag));
            own + map.values().map(|item| count_tag(item, tag)).sum::<usize>()
        }
        _ => 0,
    }
}

#[derive(Debug, PartialEq, Eq, Clone)]
struct Summary {
    recognized: usize,
    code_bodies: Vec<String>,
    tail_inside_target: bool,
    sentinel_chains: Vec<Vec<String>>,
}

fn summarize(block: &Block, source: &str) -> Result<Summary, String> {
    summarize_text(block, source)
}

fn summarize_preprocessed(block: &Block, source: &str) -> Result<Summary, String> {
    let mut text = source.to_owned();
    crate::preprocess_for_layout(&mut text, Layout::Wikidot);
    summarize_text(block, &text)
}

fn summarize_text(block: &Block, source: &str) -> Result<Summary, String> {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let result = catch_unwind(AssertUnwindSafe(|| {
        let tokenization = crate::tokenize(source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let json = serde_json::to_value(&tree.elements).expect("tree serializes");
        let footnotes =
            serde_json::to_value(&tree.footnotes).expect("footnotes serialize");
        let mut chains = Vec::new();
        ancestors_of_sentinel(&json, &mut Vec::new(), &mut chains);
        let mut footnote_hits = Vec::new();
        ancestors_of_sentinel(
            &footnotes,
            &mut vec!["footnote".to_owned()],
            &mut footnote_hits,
        );
        let (recognized, tail_inside_target) = match block.tag {
            Some(tag) => (
                count_tag(&json, tag),
                chains.iter().any(|chain| chain.iter().any(|t| t == tag)),
            ),
            None => (tree.footnotes.len(), !footnote_hits.is_empty()),
        };
        chains.extend(footnote_hits);
        chains.sort();
        chains.dedup();
        Summary {
            recognized,
            code_bodies: tree
                .code_blocks
                .iter()
                .map(|c| c.contents.to_string())
                .collect(),
            tail_inside_target,
            sentinel_chains: chains,
        }
    }));
    result.map_err(|_| "panic".to_owned())
}

fn build(block: &Block, context: usize, body: &str, blanks: &str, eol: &str) -> String {
    let (before, after) = (CONTEXTS[context].1, CONTEXTS[context].2);
    format!(
        "{before}{opener}\n{body}\n{closer}{blanks}{eol}{SENTINEL}{after}",
        opener = block.opener,
        closer = block.closer,
    )
}

#[test]
#[ignore = "exhaustive check; run through verification/block-end/run.sh"]
fn closer_blanks_recognize_terminate_and_match_bare() {
    let mut findings: BTreeMap<String, (String, usize)> = BTreeMap::new();
    let mut parses = 0usize;
    for block in BLOCKS {
        for (context, (context_name, _, _)) in CONTEXTS.iter().enumerate() {
            if *context_name == block.name {
                continue;
            }
            let bodies = if block.name == "bibliography" {
                BIBLIOGRAPHY_BODIES
            } else {
                BODIES
            };
            for body in bodies {
                for eol in LINE_ENDINGS {
                    let bare_source = build(block, context, body, "", eol);
                    let bare = summarize(block, &bare_source);
                    parses += 1;
                    for blanks in BLANKS.iter().filter(|b| !b.is_empty()) {
                        let source = build(block, context, body, blanks, eol);
                        let variant = summarize(block, &source);
                        parses += 1;
                        let mut report = |class: &str| {
                            let message = format!(
                                "{} in {} body={:?}: {}",
                                block.name, context_name, body, class
                            );
                            let entry = findings
                                .entry(message)
                                .or_insert_with(|| (source.clone(), 0));
                            entry.1 += 1;
                            if source.len() < entry.0.len() {
                                entry.0 = source.clone();
                            }
                        };
                        match (&bare, &variant) {
                            (Err(_), _) | (_, Err(_)) => report("P0 panic"),
                            (Ok(bare), Ok(variant)) => {
                                if bare.recognized > 0 && variant.recognized == 0 {
                                    report(
                                        "P0 block not recognized with trailing blanks",
                                    );
                                }
                                if variant.tail_inside_target && !bare.tail_inside_target
                                {
                                    report("P1 tail swallowed by the block");
                                }
                                if bare.recognized > 0
                                    && (bare.recognized != variant.recognized
                                        || bare.code_bodies != variant.code_bodies
                                        || bare.sentinel_chains
                                            != variant.sentinel_chains)
                                {
                                    report("P2 summary differs from the bare closer");
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    println!(
        "ORDERS-BOUND {parses} parses over {} block types",
        BLOCKS.len()
    );
    for (message, (source, count)) in &findings {
        println!("MINIMAL-FAILURE message={message} count={count} source={source:?}");
    }
}

const PREPROC_BODIES: &[&str] = &["A[!--kept--]B", "x\n[!-- line --]\ny", "[!--gone--]"];

#[test]
#[ignore = "exhaustive check; run through verification/block-end/run.sh"]
fn preproc_closers_survive_preprocessing() {
    let mut findings: BTreeMap<String, (String, usize)> = BTreeMap::new();
    let mut parses = 0usize;
    for block in BLOCKS {
        for (context, (context_name, _, _)) in CONTEXTS.iter().enumerate() {
            if *context_name == block.name {
                continue;
            }
            let bodies: Vec<&str> = if block.name == "bibliography" {
                BIBLIOGRAPHY_BODIES.to_vec()
            } else {
                BODIES
                    .iter()
                    .chain(PREPROC_BODIES.iter())
                    .copied()
                    .collect()
            };
            for body in bodies {
                for eol in LINE_ENDINGS {
                    let bare_source = build(block, context, body, "", eol);
                    let bare = summarize_preprocessed(block, &bare_source);
                    parses += 1;
                    for blanks in BLANKS.iter().filter(|b| !b.is_empty()) {
                        let source = build(block, context, body, blanks, eol);
                        let variant = summarize_preprocessed(block, &source);
                        parses += 1;
                        let mut report = |class: &str| {
                            let message = format!(
                                "preproc: {} in {} body={:?}: {}",
                                block.name, context_name, body, class
                            );
                            let entry = findings
                                .entry(message)
                                .or_insert_with(|| (source.clone(), 0));
                            entry.1 += 1;
                            if source.len() < entry.0.len() {
                                entry.0 = source.clone();
                            }
                        };
                        match (&bare, &variant) {
                            (Err(_), _) | (_, Err(_)) => report("P0 panic"),
                            (Ok(bare), Ok(variant)) => {
                                if bare.recognized > 0 && variant.recognized == 0 {
                                    report(
                                        "P0 block not recognized with trailing blanks",
                                    );
                                }
                                if variant.tail_inside_target && !bare.tail_inside_target
                                {
                                    report("P1 tail swallowed by the block");
                                }
                                if bare.recognized > 0
                                    && (bare.recognized != variant.recognized
                                        || bare.code_bodies != variant.code_bodies
                                        || bare.sentinel_chains
                                            != variant.sentinel_chains)
                                {
                                    report("P2 summary differs from the bare closer");
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    let code = &BLOCKS[0];
    debug_assert_eq!(code.name, "code");
    for blanks in ["", " "] {
        let source = build(code, 0, "A[!--kept--]B", blanks, "\n");
        let kept = matches!(
            summarize_preprocessed(code, &source),
            Ok(summary)
                if summary
                    .code_bodies
                    .iter()
                    .any(|body| body.contains("[!--kept--]"))
        );
        if !kept {
            let message = format!(
                "preproc: code in top body={:?}: {}",
                "A[!--kept--]B", "P2 comment stripped from literal code body"
            );
            findings.entry(message).or_insert_with(|| (source, 0)).1 += 1;
        }
    }
    println!(
        "PREPROC-BOUND {parses} parses through preprocess_for_layout over {} block types",
        BLOCKS.len()
    );
    for (message, (source, count)) in &findings {
        println!("MINIMAL-FAILURE message={message} count={count} source={source:?}");
    }
}

fn sentinel_chain(
    value: &Value,
    letter: &str,
    path: &mut Vec<String>,
    out: &mut Vec<Vec<String>>,
) {
    match value {
        Value::String(text) if text.split_whitespace().any(|w| w == letter) => {
            out.push(path.clone())
        }
        Value::Array(items) => {
            for item in items {
                sentinel_chain(item, letter, path, out);
            }
        }
        Value::Object(map) => {
            let tag = map
                .get("element")
                .and_then(Value::as_str)
                .map(str::to_owned);
            if let Some(tag) = &tag {
                path.push(tag.clone());
            }
            for item in map.values() {
                sentinel_chain(item, letter, path, out);
            }
            if tag.is_some() {
                path.pop();
            }
        }
        _ => {}
    }
}

#[test]
#[ignore = "exhaustive check; run through verification/block-end/run.sh"]
fn nested_same_name_pairing_depths() {
    for block in BLOCKS {
        let Some(tag) = block.tag.filter(|_| block.name != "bibliography") else {
            continue;
        };
        let source = format!(
            "{o}\nA\n{o}\nB\n{c}\nC\n{c}\nD",
            o = block.opener,
            c = block.closer
        );
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize(&source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let json = serde_json::to_value(&tree.elements).expect("tree serializes");
        let mut depths = Vec::new();
        for letter in ["A", "B", "C", "D"] {
            let mut chains = Vec::new();
            sentinel_chain(&json, letter, &mut Vec::new(), &mut chains);
            let d: Vec<usize> = chains
                .iter()
                .map(|c| c.iter().filter(|t| t.as_str() == tag).count())
                .collect();
            depths.push(format!("{letter}={d:?}"));
        }
        println!(
            "PAIRING {} depths {} blocks={} codes={}",
            block.name,
            depths.join(" "),
            count_tag(&json, tag),
            tree.code_blocks.len()
        );
    }
}
