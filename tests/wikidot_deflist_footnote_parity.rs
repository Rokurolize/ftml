/*
 * tests/wikidot_deflist_footnote_parity.rs
 *
 * ftml - Library to parse Wikidot text
 * Copyright (C) 2019-2026 Wikijump Team
 *
 * This program is free software: you can redistribute it and/or modify
 * it under the terms of the GNU Affero General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 */

use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

fn render_wikidot(source: &str) -> String {
    let page_info = PageInfo {
        page: Cow::Borrowed("deflist-footnote-parity"),
        category: None,
        site: Cow::Borrowed("syntax-differential"),
        title: Cow::Borrowed("Definition-list and footnote parity"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    };
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = source.to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = ftml::tokenize(&source);
    let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn definition_separator_inside_inline_format_still_splits() {
    let html = render_wikidot(": **a : b**");
    assert!(html.contains("<dt><strong>a</strong></dt>"), "{html}");
    assert!(html.contains("<dd><strong>b</strong></dd>"), "{html}");

    let html = render_wikidot(": @@a : b@@");
    assert!(!html.contains("<dl>"), "{html}");
}

#[test]
fn definition_list_legacy_boundaries_are_literal_or_empty_as_live() {
    let html = render_wikidot("[[ul]][[li]]\n: a : b\n[[/li]][[/ul]]");
    assert!(html.contains("<li>: a : b<br /></li>"), "{html}");

    let html = render_wikidot(": [[span]][[/span]] : def");
    assert!(html.contains("<dt></dt>"), "{html}");

    let html = render_wikidot(":  : def");
    assert!(!html.contains("<dt"), "{html}");
}

#[test]
fn first_line_clear_float_in_footnote_is_literal() {
    let html = render_wikidot("x[[footnote]]\n~~~~\n[[/footnote]]");
    assert!(html.contains("1</a>. ~~~~</div>"), "{html}");
    assert!(!html.contains("clear:both"), "{html}");
}

#[test]
fn bibliography_accepts_first_entry_on_opener_line_and_lenient_hide() {
    let html = render_wikidot(
        "Cite ((bibcite a)).\n\n[[bibliography hide=\"banana\"]]: a : Entry A\n[[/bibliography]]",
    );
    assert!(html.contains("class=\"bibcite\""), "{html}");
    assert!(
        html.contains("<div class=\"bibitem\" id=\"bibitem-1\">1. Entry A</div>"),
        "{html}"
    );
}

#[test]
fn bibliography_requires_opener_adjacent_colon_for_same_line_entry() {
    for separator in [" ", "\t", "  "] {
        let html = render_wikidot(&format!(
            "[[bibliography]]{separator}: a : Entry A\n[[/bibliography]]"
        ));
        assert!(!html.contains("class=\"bibitem\""), "{separator:?}: {html}");
        assert!(html.contains(": a : Entry A"), "{separator:?}: {html}");
    }

    let html = render_wikidot("[[bibliography]]: a : Entry A\n[[/bibliography]]");
    assert!(
        html.contains("<div class=\"bibitem\" id=\"bibitem-1\">1. Entry A</div>"),
        "{html}"
    );
}

#[test]
fn footnoteblock_keeps_unknown_legacy_attributes() {
    let html = render_wikidot(
        "A[[footnote]]one[[/footnote]]\n\n[[footnoteblock title=\"Custom\" foo=\"bar\"]]\n\nAfter",
    );
    assert!(html.contains("<div class=\"title\">Custom</div>"), "{html}");
    assert!(html.contains("<p>After</p>"), "{html}");
}

#[test]
fn footnote_inside_block_head_attribute_purifies_value_and_survives() {
    let html =
        render_wikidot("[[span class=\"x[[footnote]]in attr[[/footnote]]\"]]hi[[/span]]");
    assert!(html.contains("<span class=\"\">hi</span>"), "{html}");
    assert!(html.contains("1</a>. in attr</div>"), "{html}");

    let html = render_wikidot(
        "[[image https://example.com/a.png alt=\"a[[footnote]]in alt[[/footnote]]\"]]",
    );
    assert!(
        html.contains("[[image <a href=\"https://example.com/a.png\">"),
        "{html}"
    );
    assert!(!html.contains("<img "), "{html}");
    assert!(html.contains("1</a>. in alt</div>"), "{html}");
}
