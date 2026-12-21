use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::Render;
use ftml::render::html::HtmlRender;
use ftml::render::text::TextRender;
use ftml::settings::{WikitextMode, WikitextSettings};
use ftml::tree::SyntaxTree;
use proptest::prelude::*;
use regex::Regex;
use serde_json::Value;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const COMPATIBILITY_PANIC_WITNESS: &str = "é漢🦀\u{200b}\u{a0}[[/code]][[footnoteblock]]";

fn page_info() -> PageInfo<'static> {
    PageInfo {
        page: Cow::Borrowed("proptest-fixed-bugs"),
        category: None,
        site: Cow::Borrowed("sandbox"),
        title: Cow::Borrowed("Proptest fixed bugs"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    }
}

fn parse_tree(source: &str, layout: Layout) -> (SyntaxTree<'static>, String) {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
    let mut preprocessed = source.to_owned();
    ftml::preprocess_for_layout(&mut preprocessed, layout);
    let tokenization = ftml::tokenize(&preprocessed);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    (tree.to_owned(), format!("{errors:?}"))
}

fn pipeline_snapshot(source: &str, layout: Layout) -> (Value, String, String, String) {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
    let (tree, errors) = parse_tree(source, layout);
    let html = HtmlRender.render(&tree, &page_info, &settings);
    let text = TextRender.render(&tree, &page_info, &settings);
    (
        serde_json::to_value(&tree).expect("serialize syntax tree"),
        serde_json::to_string(&html).expect("serialize HTML output"),
        text,
        errors,
    )
}

fn render_parts(source: &str, layout: Layout) -> (Value, String, String) {
    let (tree, html, text, _) = pipeline_snapshot(source, layout);
    let html: Value = serde_json::from_str(&html).expect("round-trip HTML JSON");
    (
        tree,
        html["body"].as_str().expect("HTML body").to_owned(),
        text,
    )
}

fn exercise_pipeline(source: &str, layout: Layout) {
    let _ = pipeline_snapshot(source, layout);
}

fn token_soup_strategy() -> impl Strategy<Value = String> {
    let atom = prop_oneof![
        4 => "[a-z0-9 ._-]{1,12}".prop_map(|s| s),
        2 => Just("\n".to_owned()),
        1 => Just("\r\n".to_owned()),
        1 => Just("\t".to_owned()),
        2 => Just("[[div]]".to_owned()),
        2 => Just("[[/div]]".to_owned()),
        2 => Just("[[span class=\"x\"]]".to_owned()),
        2 => Just("[[/span]]".to_owned()),
        2 => Just("[[footnote]]".to_owned()),
        2 => Just("[[/footnote]]".to_owned()),
        2 => Just("[[footnoteblock]]".to_owned()),
        2 => Just("[[bibliography]]".to_owned()),
        2 => Just("[[/bibliography]]".to_owned()),
        2 => Just("[[math]]".to_owned()),
        2 => Just("[[/math]]".to_owned()),
        2 => Just("[[code]]".to_owned()),
        2 => Just("[[/code]]".to_owned()),
        2 => Just("[[collapsible]]".to_owned()),
        2 => Just("[[/collapsible]]".to_owned()),
        2 => Just("[[tabview]][[tab]]".to_owned()),
        2 => Just("[[/tab]][[/tabview]]".to_owned()),
        2 => Just("[[html]]".to_owned()),
        2 => Just("[[/html]]".to_owned()),
        2 => Just("@@".to_owned()),
        2 => Just("``".to_owned()),
        2 => Just("**".to_owned()),
        2 => Just("//".to_owned()),
        2 => Just("__".to_owned()),
        2 => Just("--".to_owned()),
        2 => Just(",,,,".to_owned()),
        2 => Just("[!--x--]".to_owned()),
        2 => Just("http://a".to_owned()),
        2 => Just("[[[https://example.com/x]]]".to_owned()),
        2 => Just("[https://example.com/x label]".to_owned()),
        1 => Just("> ".to_owned()),
        1 => Just("* ".to_owned()),
        1 => Just("# ".to_owned()),
        1 => Just("= ".to_owned()),
        1 => Just("+ ".to_owned()),
        1 => Just(": ".to_owned()),
        1 => Just("é漢🦀\u{200b}\u{00a0}".to_owned()),
    ];
    proptest::collection::vec(atom, 0..36).prop_map(|atoms| atoms.concat())
}

fn ascii_token_soup_strategy() -> impl Strategy<Value = String> {
    token_soup_strategy().prop_filter("ASCII complement", |source| source.is_ascii())
}

fn corpus_sources() -> &'static Vec<String> {
    static CORPUS: OnceLock<Vec<String>> = OnceLock::new();
    CORPUS.get_or_init(|| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("test");
        let mut paths = Vec::new();
        collect_ftml_paths(&root, &mut paths);
        paths.sort();
        paths
            .into_iter()
            .map(|path| fs::read_to_string(path).expect("read corpus input"))
            .collect()
    })
}

fn collect_ftml_paths(dir: &Path, paths: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read corpus directory") {
        let path = entry.expect("read corpus entry").path();
        if path.is_dir() {
            collect_ftml_paths(&path, paths);
        } else if path
            .extension()
            .is_some_and(|extension| extension == "ftml")
        {
            paths.push(path);
        }
    }
}

fn mutate_corpus_source(index: usize, mutation: usize, other_index: usize) -> String {
    let sources = corpus_sources();
    let source = &sources[index % sources.len()];
    match mutation % 5 {
        0 => source.clone(),
        1 => {
            let lines: Vec<&str> = source.split_inclusive('\n').collect();
            let insertion = other_index % (lines.len() + 1);
            let mut mutated = String::new();
            for (line_index, line) in lines.iter().enumerate() {
                if line_index == insertion {
                    mutated.push('\n');
                }
                mutated.push_str(line);
            }
            if insertion == lines.len() {
                mutated.push('\n');
            }
            mutated
        }
        2 => {
            let mut lines: Vec<String> = source.lines().map(str::to_owned).collect();
            if lines.is_empty() {
                " \t".to_owned()
            } else {
                let line = other_index % lines.len();
                lines[line].push_str(" \t");
                lines.join("\n")
            }
        }
        3 => {
            let other = &sources[other_index % sources.len()];
            format!("{source}\n\n{other}")
        }
        _ => {
            let midpoint = source.len() / 2;
            let boundary = source
                .char_indices()
                .map(|(offset, _)| offset)
                .find(|offset| *offset >= midpoint)
                .unwrap_or(source.len());
            let mut mutated = source.clone();
            mutated.insert_str(boundary, "[[footnoteblock]]");
            mutated
        }
    }
}

fn inventory_key(element: &str, data: &Value) -> Option<String> {
    match element {
        "text" | "line-break" => None,
        "container" => {
            let ctype = &data["type"];
            if ctype == "paragraph" {
                None
            } else {
                Some(format!(
                    "container:{}",
                    serde_json::to_string(ctype).expect("serialize container type")
                ))
            }
        }
        "list" => Some(format!(
            "list:{}",
            serde_json::to_string(&data["type"]).expect("serialize list type")
        )),
        "link" => Some(format!(
            "link:{}",
            data.get("type")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
        )),
        _ => Some(format!("element:{element}")),
    }
}

fn walk_inventory(value: &Value, counts: &mut BTreeMap<String, usize>) {
    match value {
        Value::Object(map) => {
            if let Some(element) = map.get("element").and_then(Value::as_str)
                && let Some(data) = map.get("data")
                && let Some(key) = inventory_key(element, data)
            {
                *counts.entry(key).or_default() += 1;
            }
            for (key, child) in map {
                if key != "table-of-contents" {
                    walk_inventory(child, counts);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                walk_inventory(item, counts);
            }
        }
        _ => {}
    }
}

fn construct_inventory(tree: &Value) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    walk_inventory(tree, &mut counts);
    counts
}

fn complete_chunk_strategy() -> impl Strategy<Value = (String, bool)> {
    prop_oneof![
        3 => "[a-zA-Z0-9]{1,18}".prop_map(|text| (text, true)),
        2 => "[a-zA-Z0-9]{1,10}".prop_map(|text| (format!("**{text}//italic//**"), false)),
        2 => Just(("[https://example.com/path label]".to_owned(), false)),
        2 => Just(("[[[https://example.com/triple]]]".to_owned(), false)),
        2 => "[a-zA-Z0-9]{1,8}".prop_map(|text| (format!("before[[footnote]]{text}[[/footnote]] after"), false)),
        2 => Just(("[[div]]\nbody\n[[/div]]".to_owned(), false)),
        2 => Just(("[[span class=\"x\"]body[[/span]]".to_owned(), false)),
        2 => Just(("* item".to_owned(), false)),
        1 => Just(("# item".to_owned(), false)),
        2 => Just(("> quote".to_owned(), false)),
        2 => Just(("[[math]]\nx\n[[/math]]".to_owned(), false)),
        1 => Just(("[[code]]\nx\n[[/code]]".to_owned(), false)),
        2 => Just(("[[collapsible]]\nbody\n[[/collapsible]]".to_owned(), false)),
        1 => Just(("[[bibliography]]\n: alpha : Alpha\n[[/bibliography]]".to_owned(), false)),
        1 => Just(("[[tabview]][[tab]]tab body[[/tab]][[/tabview]]".to_owned(), false)),
    ]
}

fn chunk_sequence_strategy() -> impl Strategy<Value = Vec<(String, bool)>> {
    (
        "[a-zA-Z0-9]{1,14}",
        proptest::collection::vec(complete_chunk_strategy(), 0..4),
    )
        .prop_map(|(first, mut rest)| {
            let mut chunks = vec![(first, true)];
            chunks.append(&mut rest);
            chunks
        })
}

fn join_chunks(chunks: &[(String, bool)], extra_blank_lines: usize) -> String {
    let separator = format!("\n\n{}", "\n".repeat(extra_blank_lines));
    chunks
        .iter()
        .map(|(chunk, _)| chunk.as_str())
        .collect::<Vec<_>>()
        .join(&separator)
}

fn join_chunks_with_plain_padding(chunks: &[(String, bool)], padding: &str) -> String {
    chunks
        .iter()
        .map(|(chunk, plain)| {
            if *plain {
                format!("{chunk}{padding}")
            } else {
                chunk.clone()
            }
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn collect_link_targets(value: &Value, targets: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            if map.get("element").and_then(Value::as_str) == Some("link")
                && let Some(target) = map["data"]["link"].as_str()
            {
                targets.push(target.to_owned());
            }
            for child in map.values() {
                collect_link_targets(child, targets);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_link_targets(item, targets);
            }
        }
        _ => {}
    }
}

fn link_targets(source: &str) -> Vec<String> {
    let (tree, _, _) = render_parts(source, Layout::Wikidot);
    let mut targets = Vec::new();
    collect_link_targets(&tree, &mut targets);
    targets
}

fn is_external_scheme_target(target: &str) -> bool {
    let lower = target.to_ascii_lowercase();
    target.starts_with("//")
        || lower.starts_with("http:")
        || lower.starts_with("https:")
        || lower.starts_with("ftp:")
        || lower.starts_with("mailto:")
        || lower.starts_with("tel:")
        || lower.starts_with("xmpp:")
        || lower.starts_with("news:")
        || lower.starts_with("sms:")
        || lower.starts_with("nntp:")
}

fn external_targets(source: &str) -> Vec<String> {
    link_targets(source)
        .into_iter()
        .filter(|target| is_external_scheme_target(target))
        .collect()
}

fn collect_footnote_refs(value: &Value, refs: &mut Vec<usize>) {
    match value {
        Value::Object(map) => {
            if map.get("element").and_then(Value::as_str) == Some("footnote")
                && let Some(index) = map["data"].as_u64()
            {
                refs.push(index as usize);
            }
            for child in map.values() {
                collect_footnote_refs(child, refs);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_footnote_refs(item, refs);
            }
        }
        _ => {}
    }
}

fn footnote_refs(tree: &Value) -> Vec<usize> {
    let mut refs = Vec::new();
    collect_footnote_refs(&tree["elements"], &mut refs);
    refs
}

fn footnote_unit_strategy() -> impl Strategy<Value = String> {
    let marker = prop_oneof![
        Just(""),
        Just("> "),
        Just("* "),
        Just("# "),
        Just("+ "),
        Just("= "),
    ];
    let body = "[a-z]{0,8}";
    let tail = "[a-z]{0,5}";
    prop_oneof![
        3 => (marker.clone(), body, tail).prop_map(|(marker, body, tail)| {
            format!("{marker}[[footnote]]{body}[[/footnote]]{tail}")
        }),
        2 => (body, tail).prop_map(|(body, tail)| {
            format!("[[footnote]]{body}\n[[/footnote]]{tail}")
        }),
        2 => (body,).prop_map(|(body,)| format!("[[footnote]]{body}\n= [[/footnote]]")),
        2 => (body,).prop_map(|(body,)| format!("[[footnote]]{body}\n> [[/footnote]]")),
        2 => (body, tail).prop_map(|(body, tail)| {
            format!("> q[[footnote]]{body}\n[[/footnote]]{tail}")
        }),
        1 => (body,).prop_map(|(body,)| format!("[[footnote]]{body}")),
        1 => (body,).prop_map(|(body,)| {
            format!("[[span]]x[[footnote]]{body}[[/span]]\n[[/footnote]]")
        }),
        1 => (body,).prop_map(|(body,)| {
            format!("[[collapsible]]x[[footnote]]{body}\n[[/collapsible]]\n[[/footnote]]")
        }),
        1 => (body,).prop_map(|(body,)| {
            format!("[[div class=x]]\n[[footnote]]{body}[[/footnote]]\n[[/div]]")
        }),
        1 => (body,).prop_map(|(body,)| {
            format!("[[footnote]]\n[[math]]{body}\n[[/footnote]]\n[[math]]\ny\n[[/math]]")
        }),
        1 => Just("[[html]][[/html]]\n[[footnote]][[/footnote]]\n[[html]][[/html]]".to_owned()),
        1 => Just("[[footnote]]@@x@@@@y@@[[/footnote]] [[footnote]]@@x@@@@y@@[[/footnote]]".to_owned()),
    ]
}

fn equation_pair_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX.get_or_init(|| {
        Regex::new(
            r#"<span class="equation-number">\((\d+)\)</span>\s*<div class="math-equation" id="equation-(\d+)""#,
        )
        .expect("equation pair regex")
    })
}

fn equation_pairs(html: &str) -> Vec<(usize, usize)> {
    equation_pair_regex()
        .captures_iter(html)
        .map(|captures| {
            (
                captures[1].parse().expect("equation visible number"),
                captures[2].parse().expect("equation id number"),
            )
        })
        .collect()
}

fn math_seed_strategy() -> impl Strategy<Value = String> {
    prop_oneof![
        3 => "[a-z]{1,8}".prop_map(|body| format!("[[math]]\n{body}\n[[/math]]")),
        2 => "[a-z]{1,8}".prop_map(|body| format!("x\\\n[[math]]{body}\n[[/math]]")),
        2 => "[a-z]{1,8}".prop_map(|body| {
            format!("[[footnote]]\n[[math]]{body}\n[[/math]]\n[[/footnote]]\n[[math]]\ny\n[[/math]]")
        }),
        2 => "[a-z]{1,8}".prop_map(|body| {
            format!("[[footnote]][[math]]{body}\n[[/&#109;ath]][[/footnote]]\n[[math]]\ny\n[[/math]]")
        }),
        2 => "[a-z]{1,8}".prop_map(|body| {
            format!("[[footnote]]\n[[math]]{body}\n[[/footnote]]\n[[math]]\ny\n[[/math]]")
        }),
    ]
}

fn percent_encode_non_ascii(input: &str) -> String {
    let mut output = String::new();
    for character in input.chars() {
        if character.is_ascii() {
            output.push(character);
        } else {
            let mut bytes = [0; 4];
            for byte in character.encode_utf8(&mut bytes).as_bytes() {
                output.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    output
}

fn first_href(html: &str) -> Option<String> {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    let regex =
        REGEX.get_or_init(|| Regex::new(r#"href="([^"]*)""#).expect("href regex"));
    regex.captures(html).map(|captures| captures[1].to_owned())
}

fn opaque_body_strategy() -> impl Strategy<Value = (usize, Vec<usize>)> {
    (0..2usize, proptest::collection::vec(0..8usize, 1..5))
}

fn opaque_body(flavor: usize, indexes: &[usize]) -> String {
    let atoms: &[&str] = if flavor == 0 {
        &["--", "[!--c--]", "**", "//", "__", "[[/a]]", "\\\n"]
    } else {
        &[
            "--",
            "...",
            "<<>>",
            "[!--c--]",
            "**",
            "//",
            "__",
            "[[footnote]]",
        ]
    };
    let mut body = String::from("x");
    for (position, index) in indexes.iter().enumerate() {
        body.push_str(atoms[index % atoms.len()]);
        body.push_str(if position % 2 == 0 { "z" } else { "y" });
    }
    body
}

fn tabview_source(view_count: usize, tab_count: usize) -> String {
    (0..view_count)
        .map(|view| {
            let tabs = (0..tab_count)
                .map(|tab| format!("[[tab]]v{view}t{tab}[[/tab]]"))
                .collect::<String>();
            format!("[[tabview]]{tabs}[[/tabview]]")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn tab_id_regex() -> &'static Regex {
    static REGEX: OnceLock<Regex> = OnceLock::new();
    REGEX
        .get_or_init(|| Regex::new(r#"id="wiki-tab-(\d+)-(\d+)""#).expect("tab id regex"))
}

fn bibliography_source(count: usize, reverse_citations: bool) -> (String, Vec<usize>) {
    let labels = ["alpha", "beta", "gamma", "delta"];
    let mut citation_indexes: Vec<usize> = (0..count).collect();
    if reverse_citations {
        citation_indexes.reverse();
    }
    let citations = citation_indexes
        .iter()
        .map(|index| format!("((bibcite {}))", labels[*index]))
        .collect::<Vec<_>>()
        .join(" ");
    let definitions = (0..count)
        .map(|index| format!(": {} : Text {index}", labels[index]))
        .collect::<Vec<_>>()
        .join("\n");
    (
        format!("{citations}\n[[bibliography]]\n{definitions}\n[[/bibliography]]"),
        citation_indexes,
    )
}

fn attribute_value_from_tree(tree: &Value, name: &str) -> Option<String> {
    tree["elements"].as_array()?.first()?["data"]["attributes"][name]
        .as_str()
        .map(str::to_owned)
}

#[test]
fn compatibility_panic_witness_rendering_is_deterministic() {
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        let first = pipeline_snapshot(COMPATIBILITY_PANIC_WITNESS, layout);
        let second = pipeline_snapshot(COMPATIBILITY_PANIC_WITNESS, layout);
        assert_eq!(first, second);
    }
}

#[test]
fn strict_url_trailing_comment_after_bridged_comment_does_not_panic() {
    let witnesses = [
        "\nhttp://a[!--x--]``[!--x--]\n",
        "http://a[!--x--]b[!--y--]\n",
        "http://a[!--x--]b[!--y--] tail",
        "http://a[!--x--]b[!--unclosed tail",
    ];
    for source in witnesses {
        for layout in [Layout::Wikidot, Layout::Wikijump] {
            let first = pipeline_snapshot(source, layout);
            let second = pipeline_snapshot(source, layout);
            assert_eq!(
                first, second,
                "nondeterministic pipeline for {source:?} in {layout:?}"
            );
        }
    }
    let (_, html, _) =
        render_parts("http://a[!--x--]b[!--unclosed tail", Layout::Wikijump);
    assert!(
        html.contains(r#"href="http://ab""#) && html.contains("unclosed tail"),
        "unclosed trailing comment should remain after bridged URL: {html}"
    );
}

#[test]
fn dash_flatten_span_close_guard_witness_does_not_panic() {
    let source = "//--[[/span]]//``[[html]]--``";
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        let (_, html, text) = render_parts(source, layout);
        assert!(
            !html.contains('\u{fffd}') && !text.contains('\u{fffd}'),
            "replacement marker leaked in {layout:?}: html={html:?} text={text:?}",
        );
        assert!(
            !html.contains('\u{2}') && !text.contains('\u{2}'),
            "segment guard leaked in {layout:?}: html={html:?} text={text:?}",
        );
    }
    let (_, html, _) = render_parts(source, Layout::Wikidot);
    assert_eq!(html, "<p><em>&#8212;[[/span]]</em>[[html]]--</p>");
}

#[test]
fn truncate_strike_deep_span_close_guard_witness_does_not_panic() {
    let source = "[[/span]]--//--//[[html]]--[[/span]]0//";
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        let (_, html, text) = render_parts(source, layout);
        assert!(
            !html.contains('\u{fffd}') && !text.contains('\u{fffd}'),
            "replacement marker leaked in {layout:?}: html={html:?} text={text:?}",
        );
        assert!(
            !html.contains('\u{2}') && !text.contains('\u{2}'),
            "segment guard leaked in {layout:?}: html={html:?} text={text:?}",
        );
    }
    let (_, html, _) = render_parts(source, Layout::Wikidot);
    assert_eq!(html, "<p>[[/span]][[html]]&#8212;[[/span]]0//</p>");
}

#[test]
fn truncate_strike_deep_link_atom_with_dash_pair_does_not_panic() {
    for (source, expected) in [
        (
            "--//--//[[html]][https://example.com a--b]x--0//",
            "<p>[[html]]<a href=\"https://example.com\">a--b</a>x&#8212;0//</p>",
        ),
        (
            "--//--//[[html]]--[https://example.com a--b]--0//",
            "<p>[[html]]<span style=\"text-decoration: line-through;\"><a href=\"https://example.com\">a--b</a></span>0//</p>",
        ),
        (
            "[[/span]]--//--//[[html]][[[a--b]]]x--0//",
            "<p>[[/span]][[html]]<a href=\"/a-b\">a--b</a>x&#8212;0//</p>",
        ),
    ] {
        for layout in [Layout::Wikidot, Layout::Wikijump] {
            let (_, html, text) = render_parts(source, layout);
            assert!(
                !html.contains('\u{fffd}')
                    && !text.contains('\u{fffd}')
                    && !html.contains('\u{1}')
                    && !text.contains('\u{1}'),
                "internal marker leaked in {layout:?} for {source:?}: html={html:?} text={text:?}",
            );
        }
        let (_, html, _) = render_parts(source, Layout::Wikidot);
        assert_eq!(html, expected, "{source}");
    }
}

#[test]
fn inline_quirks_span_close_link_html_and_rawold_match_wikidot() {
    for (source, expected) in [
        (
            "[[/span]]--//--//[[html]][https://example.com a--b]x--0//",
            "<p>[<a href=\"/span]]--//--//[[html]][https://example.com\">a--b</a>x&#8212;0//</p>",
        ),
        (
            "[[span]]x[[/span]]--//--//[[html]][https://example.com a--b]x--0//",
            "<p><span>x</span>[[html]]<a href=\"https://example.com\">a--b</a>x&#8212;0//</p>",
        ),
        (
            "[[/span]]--//--//[[html]][[[a--b]]]//--",
            "<p>[[/span]][[html]]<a href=\"/a-b\">a--b</a>//&#8212;</p>",
        ),
        (
            "--//--//[[html]]//a[https://example.com b--c]d--//x--0//",
            "<p>[[html]]<em>a<a href=\"https://example.com\">b--c</a>d</em><span style=\"text-decoration: line-through;\">x</span>0//</p>",
        ),
        (
            "--//--//[[html]]//a--[https://example.com b--c]--d//x--0//",
            "<p>[[html]]<em>a<span style=\"text-decoration: line-through;\"><a href=\"https://example.com\">b--c</a></span>d</em>x&#8212;0//</p>",
        ),
        ("//--//``x--``", "<p><em>&#8212;</em>x--</p>"),
        (
            "//--//``x'y--``",
            "<p><span style=\"text-decoration: line-through;\">&#8216;`x&#8217;y</span>``</p>",
        ),
        ("//--//``a```", "<p><em>&#8212;</em>a`</p>"),
        ("//--//````x--``", "<p><em>&#8212;</em>``x--</p>"),
        ("//--//`````x--``", "<p><em>&#8212;</em>```x--</p>"),
        ("//--//```x", "<p><em>&#8212;</em>```x</p>"),
        (
            "//--//`` ``x--``",
            "<p><span style=\"text-decoration: line-through;\">x</span>``</p>",
        ),
        ("//--//``x", "<p><em>&#8212;</em>``x</p>"),
        ("//--//``x\n\ny--``", "<p><em>&#8212;</em>x y--</p>"),
        (
            "//--//@@``@@x--``",
            "<p><span style=\"text-decoration: line-through;\"><span style=\"white-space: pre-wrap;\">``</span>x</span>``</p>",
        ),
        ("//--//``a@@``b@@--``", "<p><em>&#8212;</em></p>"),
        ("[[/span]] | [[ol]][[/ol]]]]", "<p>[[/span]] |</p>\n]]"),
    ] {
        let (_, html, _) = render_parts(source, Layout::Wikidot);
        assert_eq!(html, expected, "{source}");
    }
}

#[test]
fn inline_residuals_round5_match_wikidot() {
    for (source, expected) in [
        (
            "--//--//[[html]]\n<b>hi</b>\n[[/html]]//--",
            "<p>[[html]]<br />\n&lt;b&gt;hi&lt;/b&gt;<br />\n[[/html]]//&#8212;</p>",
        ),
        (
            "--//--//[[html]]<b>hi</b>[[/html]]//--",
            "<p>[[html]]&lt;b&gt;hi&lt;/b&gt;[[/html]]//&#8212;</p>",
        ),
        (
            "--//--//[[html]]>b[[/html]]//--",
            "<p>[[html]]&gt;b[[/html]]//&#8212;</p>",
        ),
        (
            "//--//``a'``x--``",
            "<p><span style=\"text-decoration: line-through;\">a'x</span>``</p>",
        ),
        ("``a'``x--``", "<p>a'x&#8212;``</p>"),
        ("``a'``", "<p>a'</p>"),
        ("``'``", "<p>'</p>"),
        ("``a'`` ``b--``", "<p>a' b--</p>"),
        ("``a''``x--``", "<p>&#8220;a&#8221;x--</p>"),
        (
            "``a'@@``@@x--``",
            "<p>&#8216;`a&#8217;<span style=\"white-space: pre-wrap;\">``</span>x&#8212;``</p>",
        ),
        ("[[#ifexpr 1 == 1 | ``a'`` | x]]", "<p>a'</p>"),
        ("--//--//[[foo]]//x//--", "<p>[[foo]]<em>x</em>&#8212;</p>"),
        ("--//--//[[bar]]//x--", "<p>[[bar]]//x&#8212;</p>"),
        ("--//--//[[a]]//x//--", "<p>[[a]]<em>x</em>&#8212;</p>"),
        ("--//--//[[div]]//x//--", "<p>[[div]]<em>x</em>&#8212;</p>"),
        (
            "--//--//[[/div]]//x//--",
            "<p>[[/div]]<em>x</em>&#8212;</p>",
        ),
        ("--//--//[x]//x//--", "<p>[x]<em>x</em>&#8212;</p>"),
        ("--//--//*//x//--", "<p>*<em>x</em>&#8212;</p>"),
        ("--//--//+//x//--", "<p>+<em>x</em>&#8212;</p>"),
        ("--//--//#//x//--", "<p>#<em>x</em>&#8212;</p>"),
        ("--//--//@@//x//--", "<p>@@<em>x</em>&#8212;</p>"),
        ("--//--//[[$//x//--", "<p>[[$<em>x</em>&#8212;</p>"),
        ("  * //x//", "<p>* <em>x</em></p>"),
        ("  > //x//", "<p>&gt; <em>x</em></p>"),
        ("[[/div]] | [[ul]][[/ul]]]]", "<p>[[/div]] |</p>\n]]"),
        ("[[/div]] | [[ol]][[/ol]]]]", "<p>[[/div]] |</p>\n]]"),
        ("[[/div]] | [[ul]][[/ul]] x]", "<p>[[/div]] |</p>\nx]"),
        ("[[/div]] | [[ul]] [[/ul]]]", "<p>[[/div]] |</p>\n]"),
        (
            "[[/div]] | [[ul]]x]",
            "<p>[<a href=\"/div]]\">| [[ul</a>]x]</p>",
        ),
        (
            "[[/div]] | [[collapsible]]x]",
            "<p>[<a href=\"/div]]\">| [[collapsible</a>]x]</p>",
        ),
        (
            "[[/span]] [[/div]]",
            "<p>[<a href=\"/span]]\">[[/div</a>]</p>",
        ),
    ] {
        let (_, html, _) = render_parts(source, Layout::Wikidot);
        assert_eq!(html, expected, "{source}");
    }
    for (source, prefix) in [
        (
            "[[/span]] | [[collapsible]]a[[/collapsible]]]]",
            "[[/span]] |\n",
        ),
        (
            "[[/div]] | [[collapsible]]a[[/collapsible]]]]",
            "[[/div]] |\n",
        ),
    ] {
        let (_, html, _) = render_parts(source, Layout::Wikidot);
        assert!(
            html.starts_with(&format!("{prefix}<div class=\"collapsible-block\">"))
                && html.ends_with("</div>\n]]"),
            "{source}: {html}",
        );
    }
    let backticks = "``".repeat(2000);
    let (_, html, _) = render_parts(&backticks, Layout::Wikidot);
    assert_eq!(html, format!("<p>{backticks}</p>"));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(192))]

    #[test]
    fn token_soup_never_panics_across_the_public_pipeline(source in token_soup_strategy()) {
        exercise_pipeline(COMPATIBILITY_PANIC_WITNESS, Layout::Wikidot);
        exercise_pipeline(COMPATIBILITY_PANIC_WITNESS, Layout::Wikijump);
        exercise_pipeline(&source, Layout::Wikidot);
        exercise_pipeline(&source, Layout::Wikijump);
    }

    #[test]
    fn ascii_token_soup_never_panics_across_the_public_pipeline(
        source in ascii_token_soup_strategy(),
    ) {
        exercise_pipeline(&source, Layout::Wikidot);
        exercise_pipeline(&source, Layout::Wikijump);
    }

    #[test]
    fn rendering_is_deterministic_across_repeated_parses_and_renders(
        source in token_soup_strategy(),
    ) {
        for layout in [Layout::Wikidot, Layout::Wikijump] {
            let first = pipeline_snapshot(&source, layout);
            let second = pipeline_snapshot(&source, layout);
            prop_assert_eq!(first, second, "nondeterministic pipeline for {:?} in {:?}", source, layout);
        }
    }

    #[test]
    fn ascii_token_soup_rendering_is_deterministic_across_repeated_parses_and_renders(
        source in ascii_token_soup_strategy(),
    ) {
        for layout in [Layout::Wikidot, Layout::Wikijump] {
            let first = pipeline_snapshot(&source, layout);
            let second = pipeline_snapshot(&source, layout);
            prop_assert_eq!(first, second, "nondeterministic pipeline for {:?} in {:?}", source, layout);
        }
    }

    #[test]
    fn corpus_seeded_mutants_never_panic(
        index in 0..corpus_sources().len(),
        mutation in 0..5usize,
        other_index in 0..corpus_sources().len(),
    ) {
        let source = mutate_corpus_source(index, mutation, other_index);
        exercise_pipeline(&source, Layout::Wikidot);
        exercise_pipeline(&source, Layout::Wikijump);
    }

    #[test]
    fn internal_replacement_markers_never_leak_into_output(source in ascii_token_soup_strategy()) {
        prop_assume!(!source.contains('\u{fffd}'));
        for layout in [Layout::Wikidot, Layout::Wikijump] {
            let (_, html, text) = render_parts(&source, layout);
            prop_assert!(
                !html.contains('\u{fffd}') && !text.contains('\u{fffd}'),
                "replacement marker leaked in {:?} for {:?}: html={:?} text={:?}", layout, source, html, text,
            );
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn blank_padding_between_complete_chunks_preserves_construct_inventory(
        chunks in chunk_sequence_strategy(),
        extra_blank_lines in 1..=2usize,
    ) {
        let baseline = join_chunks(&chunks, 0);
        let perturbed = join_chunks(&chunks, extra_blank_lines);
        let (baseline_tree, _, _) = render_parts(&baseline, Layout::Wikidot);
        let (perturbed_tree, _, _) = render_parts(&perturbed, Layout::Wikidot);
        prop_assert_eq!(
            construct_inventory(&baseline_tree),
            construct_inventory(&perturbed_tree),
            "blank padding changed construct inventory\nbaseline={:?}\nperturbed={:?}", baseline, perturbed,
        );
    }

    #[test]
    fn trailing_horizontal_whitespace_on_plain_lines_preserves_construct_inventory(
        chunks in chunk_sequence_strategy(),
        padding in prop_oneof![Just(" "), Just("\t"), Just(" \t")],
    ) {
        let baseline = join_chunks(&chunks, 0);
        let perturbed = join_chunks_with_plain_padding(&chunks, padding);
        let (baseline_tree, _, _) = render_parts(&baseline, Layout::Wikidot);
        let (perturbed_tree, _, _) = render_parts(&perturbed, Layout::Wikidot);
        prop_assert_eq!(
            construct_inventory(&baseline_tree),
            construct_inventory(&perturbed_tree),
            "trailing whitespace changed construct inventory\nbaseline={:?}\nperturbed={:?}", baseline, perturbed,
        );
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(192))]

    #[test]
    fn double_bracket_freelinks_keep_the_settled_greedy_trailing_word_extent(
        scheme in prop_oneof![Just("http"), Just("https"), Just("ftp")],
        host in "[a-z]{1,6}",
        trailing in "[a-z0-9]{1,4}",
    ) {
        let bare = format!("{scheme}://{host}");
        let source = format!("[[{bare}]]{trailing}");
        let expected = format!("{bare}]]{trailing}");
        prop_assert_eq!(
            external_targets(&source),
            vec![expected],
            "greedy double-bracket freelink extent changed for {:?}", source,
        );
    }

    #[test]
    fn doubled_open_scheme_links_preserve_trailing_close_bracket_runs(
        close_count in 2..=6usize,
        label in "[a-z]{1,8}",
    ) {
        let source = format!("[[http://x {label}{}", "]".repeat(close_count));
        let (_, html, text) = render_parts(&source, Layout::Wikidot);
        prop_assert_eq!(external_targets(&source), vec!["http://x".to_owned()]);
        prop_assert!(
            html.contains("<a href=\"http://x\">"),
            "doubled-open scheme link missing for {:?}: {:?}",
            source,
            html,
        );
        prop_assert_eq!(text, format!("[{label}{}", "]".repeat(close_count - 1)));
    }

    #[test]
    fn footnoteblock_is_transparent_inside_bare_freelinks(
        scheme in prop_oneof![Just("http"), Just("https"), Just("ftp")],
        left in "[a-z]{0,5}",
        right in "[a-z]{0,5}",
    ) {
        let source = format!("{scheme}://x/{left}[[footnoteblock]]{right}");
        let expected = format!("{scheme}://x/{left}{right}");
        prop_assert_eq!(
            external_targets(&source),
            vec![expected],
            "footnoteblock split or survived in bare freelink {:?}", source,
        );
    }

    #[test]
    fn lowercase_triple_bracket_scheme_links_percent_encode_unicode_targets(
        unicode in prop_oneof![
            Just('—'),
            Just('é'),
            Just('中'),
            Just('\u{200b}'),
            Just('\u{00a0}'),
            Just('\u{feff}'),
            Just('«'),
        ],
        fragment in any::<bool>(),
    ) {
        let fragment_text = if fragment { "#" } else { "" };
        let raw_target = format!("http://x{unicode}{fragment_text}");
        let source = format!("[[[{raw_target}]]]");
        let (_, html, text) = render_parts(&source, Layout::Wikidot);
        let href = first_href(&html).expect("triple-bracket scheme link should render");
        prop_assert_eq!(href, percent_encode_non_ascii(&raw_target));
        if fragment {
            prop_assert_eq!(text, format!("http://x{unicode}"));
        }
    }

    #[test]
    fn mixed_case_triple_bracket_scheme_links_preserve_ascii_targets(
        scheme in prop_oneof![
            Just("HTTP"),
            Just("Http"),
            Just("hTTP"),
            Just("HTTPS"),
            Just("FtP"),
            Just("SSH"),
        ],
        labeled in any::<bool>(),
    ) {
        let target = format!("{scheme}://a");
        let source = if labeled {
            format!("[[[{target}|label]]]")
        } else {
            format!("[[[{target}]]]")
        };
        let (_, html, text) = render_parts(&source, Layout::Wikidot);
        let href = first_href(&html).expect("mixed-case scheme link should render");
        let expected_href = format!("/{}:a", scheme.to_ascii_lowercase());
        prop_assert_eq!(href, expected_href);
        if !labeled {
            prop_assert_eq!(text, "//a");
        }
    }

    #[test]
    fn mixed_case_triple_bracket_scheme_links_percent_encode_unicode_targets_candidate(
        shape in 0..3usize,
        unicode in prop_oneof![
            Just('—'),
            Just('é'),
            Just('中'),
            Just('\u{200b}'),
            Just('\u{00a0}'),
            Just('\u{feff}'),
            Just('«'),
        ],
        fragment in any::<bool>(),
    ) {
        let (_, minimal_html, _) = render_parts("[[[HTTP://x—]]]", Layout::Wikidot);
        let minimal_href = first_href(&minimal_html).expect("mixed-case unicode scheme link should render");
        prop_assert_eq!(minimal_href, "/http:x");
        let (scheme, separator) = match shape {
            0 => ("HTTP", "//"),
            1 => ("ftp", "//"),
            _ => ("tel", ""),
        };
        let host = if shape == 2 { "a" } else { "x" };
        let raw_target = if shape == 2 {
            format!("{scheme}:{host}")
        } else {
            let fragment_text = if fragment { "#" } else { "" };
            format!("{scheme}:{separator}{host}{unicode}{fragment_text}")
        };
        let source = format!("[[[{raw_target}]]]");
        let (_, html, text) = render_parts(&source, Layout::Wikidot);
        let href = first_href(&html).expect("triple-bracket scheme link should render");
        if shape == 0 {
            // Mixed-case `HTTP://...` is normalized as a local page category link in Wikidot PHP.
            prop_assert!(href.starts_with("/http:x"), "unexpected href: {href}");
        } else if shape == 2 {
            // `tel:a` is normalized as a local page category link in Wikidot PHP.
            prop_assert_eq!(href, "/tel:a");
        } else {
            prop_assert_eq!(href, percent_encode_non_ascii(&raw_target));
            if fragment {
                prop_assert_eq!(text, format!("{scheme}:{separator}{host}{unicode}"));
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn well_formed_footnote_runs_allocate_every_reference_sequentially(
        count in 1..=5usize,
        suffix in "[a-z]{0,5}",
    ) {
        let source = (0..count)
            .map(|index| format!("t{index}[[footnote]]note{index}{suffix}[[/footnote]]"))
            .collect::<Vec<_>>()
            .join("\n\n");
        let (tree, _, _) = render_parts(&source, Layout::Wikidot);
        prop_assert_eq!(footnote_refs(&tree), (1..=count).collect::<Vec<_>>());
        prop_assert_eq!(tree["footnotes"].as_array().map(Vec::len), Some(count));
    }

    #[test]
    fn adversarial_footnote_seams_keep_allocation_bounded_unique_and_ordered(
        units in proptest::collection::vec(footnote_unit_strategy(), 1..4),
    ) {
        let source = units.join("\n");
        let (tree, _, _) = render_parts(&source, Layout::Wikidot);
        let refs = footnote_refs(&tree);
        let footnote_count = tree["footnotes"].as_array().map_or(0, Vec::len);
        for (index, reference) in refs.iter().enumerate() {
            prop_assert!(
                *reference >= 1 && *reference <= footnote_count,
                "footnote reference outside allocation: refs={:?} count={} source={:?}", refs, footnote_count, source,
            );
            if index > 0 {
                prop_assert!(
                    *reference > refs[index - 1],
                    "footnote references duplicated or reordered: refs={:?} source={:?}", refs, source,
                );
            }
        }
    }

    #[test]
    fn well_formed_math_runs_number_equations_in_document_order(
        count in 1..=4usize,
    ) {
        let source = (0..count)
            .map(|index| format!("[[math]]\nx{index}\n[[/math]]"))
            .collect::<Vec<_>>()
            .join("\n");
        let (_, html, _) = render_parts(&source, Layout::Wikidot);
        let pairs = equation_pairs(&html);
        prop_assert_eq!(
            pairs,
            (1..=count).map(|index| (index, index)).collect::<Vec<_>>(),
        );
    }

    #[test]
    fn math_footnote_seams_never_duplicate_or_skip_equation_allocations(
        seeds in proptest::collection::vec(math_seed_strategy(), 1..3),
    ) {
        let source = seeds.join("\n");
        let (_, html, _) = render_parts(&source, Layout::Wikidot);
        let pairs = equation_pairs(&html);
        let mut visible_numbers = BTreeSet::new();
        let mut ids = BTreeSet::new();
        for (visible, id) in pairs {
            prop_assert_eq!(visible, id, "equation visible/id mismatch in {:?}", source);
            prop_assert!(visible_numbers.insert(visible), "duplicate equation number in {:?}", source);
            prop_assert!(ids.insert(id), "duplicate equation id in {:?}", source);
        }
        if !ids.is_empty() {
            let expected = (1..=ids.len()).collect::<BTreeSet<_>>();
            prop_assert_eq!(ids, expected, "equation allocation skipped a number in {:?}", source);
        }
    }

    #[test]
    fn tabview_panel_ids_start_at_zero_for_every_view(
        view_count in 1..=4usize,
        tab_count in 1..=3usize,
    ) {
        let source = tabview_source(view_count, tab_count);
        let (_, html, _) = render_parts(&source, Layout::Wikidot);
        let actual = tab_id_regex()
            .captures_iter(&html)
            .map(|captures| {
                (
                    captures[1].parse::<usize>().expect("tabview index"),
                    captures[2].parse::<usize>().expect("tab index"),
                )
            })
            .collect::<Vec<_>>();
        let expected = (0..view_count)
            .flat_map(|_view| (0..tab_count).map(|tab| (0, tab)))
            .collect::<Vec<_>>();
        prop_assert_eq!(actual, expected);
    }

    #[test]
    fn valid_bibliography_citations_resolve_to_sequentially_numbered_entries(
        count in 1..=4usize,
        reverse_citations in any::<bool>(),
    ) {
        let (source, citation_indexes) = bibliography_source(count, reverse_citations);
        let (_, html, _) = render_parts(&source, Layout::Wikidot);
        let item_regex = Regex::new(r#"id="bibitem-(\d+)""#).expect("bibitem regex");
        let items = item_regex
            .captures_iter(&html)
            .map(|captures| captures[1].parse::<usize>().expect("bibitem number"))
            .collect::<Vec<_>>();
        prop_assert_eq!(items, (1..=count).collect::<Vec<_>>());
        let cite_regex = Regex::new(r#"scrollToReference\('bibitem-(\d+)'\)"#).expect("bibcite regex");
        let citations = cite_regex
            .captures_iter(&html)
            .map(|captures| captures[1].parse::<usize>().expect("bibcite number"))
            .collect::<Vec<_>>();
        let expected = citation_indexes.into_iter().map(|index| index + 1).collect::<Vec<_>>();
        prop_assert_eq!(citations, expected);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn opaque_code_and_literal_span_bodies_survive_verbatim(
        (flavor, indexes) in opaque_body_strategy(),
    ) {
        let body = opaque_body(flavor, &indexes);
        let source = if flavor == 0 {
            format!("``{body}``")
        } else {
            format!("@@{body}@@")
        };
        let (_, _, text) = render_parts(&source, Layout::Wikidot);
        let expected = if flavor == 0 {
            body.replace('\n', " ")
        } else {
            body
        };
        prop_assert_eq!(text, expected, "opaque body changed for {:?}", source);
    }

    // The original statement asserted that the `@@` body stays visible as opaque
    // text inside a double-backtick code span. The reference does not have that
    // behavior: it renders an empty paragraph shell, and PR #1679 made FTML match.
    // Excluded shapes with different measured reference output: a space-only code
    // span (`<p> </p>`), `` ``@<x>@`` ``, `` ``@@x@@@@y@@`` ``, and raw bodies
    // padded with spaces inside the code span.
    #[test]
    fn code_span_holding_only_a_raw_block_keeps_the_empty_paragraph_shell(
        left in "[a-z]{0,4}",
        right in "[a-z]{0,4}",
    ) {
        let (_, minimal_html, minimal_text) = render_parts("``@@x@@``", Layout::Wikidot);
        prop_assert_eq!(minimal_html, "<p></p>");
        prop_assert!(!minimal_text.contains("@@x@@"));

        let body = format!("@@{left}x{right}@@");
        let source = format!("``{body}``");
        let (_, html, text) = render_parts(&source, Layout::Wikidot);
        prop_assert_eq!(html, "<p></p>", "raw-only code span lost its shell for {:?}", source);
        prop_assert!(!text.contains(&body), "raw body became visible text for {:?}: {:?}", source, text);
    }

    #[test]
    fn measured_empty_constructs_keep_their_owning_shell(
        shape in 0..7usize,
        variation in 0..3usize,
    ) {
        let (source, expected): (String, String) = match shape {
            0 => {
                let shells = vec!["@@@@"; variation + 1].join("\n\n");
                (shells, String::new())
            },
            1 => (format!("{}\\", " ".repeat(variation + 1)), "<br />".to_owned()),
            2 => {
                let value = ["x", "yy", "z-z"][variation];
                (
                    format!("[[span class=\"{value}\"]][[/span]]"),
                    String::new(),
                )
            }
            3 => (
                format!("{}[!--{}--]", " ".repeat(variation + 1), ["", "x", " x "][variation]),
                "<p></p>".to_owned(),
            ),
            4 => ("> ,,,,".to_owned(), "<blockquote><p></p></blockquote>".to_owned()),
            5 => {
                let ordered = variation == 2;
                let marker = if ordered { '#' } else { '*' };
                let list = if ordered { "ol" } else { "ul" };
                (
                    format!("{marker} {{{{ }}}}\n"),
                    format!("<{list}>\n<li></li>\n</{list}>"),
                )
            }
            _ => ("> * ".to_owned(), "<blockquote></blockquote>".to_owned()),
        };
        let (_, html, _) = render_parts(&source, Layout::Wikidot);
        if expected.is_empty() {
            prop_assert_eq!(
                html,
                "",
                "empty construct should prune for {:?}",
                source,
            );
        } else {
            prop_assert!(
                html.contains(&expected),
                "owning shell missing for {:?}: html={:?} expected={:?}",
                source,
                html,
                expected,
            );
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn named_block_attribute_escape_delete_values_are_preserved(
        attribute in prop_oneof![Just("class"), Just("style"), Just("data-x"), Just("role")],
        control in prop_oneof![Just('\u{1b}'), Just('\u{7f}')],
        position in 0..3usize,
    ) {
        let value = match position {
            0 => format!("{control}x"),
            1 => format!("a{control}b"),
            _ => format!("x{control}"),
        };
        let source = format!("[[div {attribute}=\"{value}\"]]\nx\n[[/div]]");
        let (tree, _, _) = render_parts(&source, Layout::Wikidot);
        prop_assert_eq!(attribute_value_from_tree(&tree, attribute), Some(value));
    }

    #[test]
    fn interior_c0_and_unicode_separator_id_values_are_preserved(
        control in prop_oneof![
            Just('\u{0}'),
            Just('\u{1}'),
            Just('\u{8}'),
            Just('\u{e}'),
            Just('\u{1b}'),
            Just('\u{1f}'),
            Just('\u{a0}'),
            Just('\u{2000}'),
            Just('\u{2003}'),
            Just('\u{3000}'),
        ],
    ) {
        let value = format!("a{control}b");
        let source = format!("[[div id=\"{value}\"]]\nx\n[[/div]]");
        let (tree, _, _) = render_parts(&source, Layout::Wikidot);
        prop_assert_eq!(
            attribute_value_from_tree(&tree, "id"),
            Some(format!("u-{value}")),
        );
    }

    #[test]
    fn measured_block_attribute_control_and_unicode_values_are_preserved_candidate(
        shape in 0..3usize,
        position in 0..3usize,
        control in prop_oneof![
            Just('\u{1b}'),
            Just('\u{7f}'),
            Just('\u{0}'),
            Just('\u{1}'),
            Just('\u{8}'),
            Just('\u{e}'),
            Just('\u{1f}'),
            Just('\u{a0}'),
            Just('\u{2000}'),
            Just('\u{2003}'),
            Just('\u{3000}'),
        ],
    ) {
        let minimal_source = "[[div id=\"a\u{7f}b\"]]\nx\n[[/div]]";
        let (minimal_tree, _, _) = render_parts(minimal_source, Layout::Wikidot);
        prop_assert_eq!(
            attribute_value_from_tree(&minimal_tree, "id"),
            Some("u-a\u{7f}b".to_owned()),
        );
        let core = match position {
            0 => format!("{control}x"),
            1 => format!("a{control}b"),
            _ => format!("x{control}"),
        };
        let (attribute, expected_attribute) = match shape {
            0 => ("class", "class"),
            1 => ("data-x", "data-x"),
            _ => ("id", "id"),
        };
        let source = format!("[[div {attribute}=\"{core}\"]]\nx\n[[/div]]");
        let (tree, _, _) = render_parts(&source, Layout::Wikidot);
        let actual = attribute_value_from_tree(&tree, expected_attribute)
            .expect("measured attribute should be present");
        if shape == 2 {
            if control == '\u{a0}' || control == '\u{2000}' || control == '\u{2003}' || control == '\u{3000}' || position == 1 {
                prop_assert_eq!(actual, format!("u-{core}"));
            }
        } else if control == '\u{1b}' || control == '\u{7f}' {
            prop_assert_eq!(actual, core);
        }
    }
}
