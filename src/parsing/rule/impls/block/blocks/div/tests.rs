/*
 * parsing/rule/impls/block/blocks/div/tests.rs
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
use crate::render::{Render, html::HtmlRender};
use crate::settings::{WikitextMode, WikitextSettings};

#[test]
fn wikidot_refcorr137_div_anchor_and_dotall_pairs() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let cases = [
        (
            "i243-w42-s7-25-anchor-before-close-div",
            "[[div class=\"d1\"]]\n[[a_ href=\"/foo\"]]link1[[/a]]\n[[/div]]\n\n[[div_ class=\"d2\"]]\n[[a_ href=\"/bar\"]]link2[[/a]]\n[[/div]]",
            "<p>[[div class=&quot;d1&quot;]]<a href=\"/foo\">link1</a>[<a href=\"/div]][[div_\">class=&quot;d2&quot;</a>]<a href=\"/bar\">link2</a>[[/div]]</p>",
        ),
        (
            "i243-single-div-anchor-close",
            "[[div class=\"d1\"]]\n[[a_ href=\"/foo\"]]link1[[/a]]\n[[/div]]",
            "<p>[[div class=&quot;d1&quot;]]<a href=\"/foo\">link1</a>[[/div]]</p>",
        ),
        (
            "i244-div-dotall-same-line-text",
            "[[div_ class=\"a\"]]\n[[div class=\"b\"]]inline text\n[[/div]]\n[[/div]]",
            "<div class=\"a\">[[div class=&quot;b&quot;]]inline text</div><br />\n[[/div]]",
        ),
        (
            "ctrl-i243-anchor-before-open-div",
            "[[a_ href=\"/foo\"]]link1[[/a]]\n[[div_ class=\"d2\"]]\nbody\n[[/div]]",
            "<a href=\"/foo\">link1</a><div class=\"d2\">body</div>",
        ),
        (
            "ctrl-i243-anchor-before-heading",
            "[[a_ href=\"/foo\"]]link1[[/a]]\n+ Heading",
            "<a href=\"/foo\">link1</a><h1 id=\"toc0\"><span>Heading</span></h1>",
        ),
        (
            "ctrl-i243-refcorr99-scored-nested-in-div",
            "[[div class=\"case-p06\"]]\n[[a_ href=\"/1\"]]a [[a href=\"/2\"]]b[[/a]] c[[/a]]\n[[/div]]",
            "<p>[[div class=&quot;case-p06&quot;]]<a href=\"/1\">a</a> <a href=\"/2\">b</a> c<br />\n[[/div]]</p>",
        ),
        (
            "ctrl-i244-refcorr123-adjacent-close-div",
            "[[div class=\"a\"]]\n[[div class=\"b\"]][[/div]]\n[[/div]]",
            "<div class=\"a\"><div class=\"b\"></div></div>",
        ),
        (
            "ctrl-i244-normal-nested-divs",
            "[[div_ class=\"a\"]]\n[[div class=\"b\"]]\nhi\n[[/div]]\n[[/div]]",
            "<div class=\"a\"><div class=\"b\"><p>hi</p></div></div>",
        ),
    ];
    for (id, raw_source, expected) in cases {
        let mut source = raw_source.to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(html, expected, "{id}");
    }

    // Verify block_pairs rejects inner [[div]] heads followed by a paired
    // scored [[span_]]/[[a_]] so the enclosing [[div_]] pairs with the
    // first [[/div]] rather than letting the inner div consume it (#244).
    for (id, raw_source, first_closer_byte) in [
        (
            "i244-w42-s7-30-div-dotall-span-anchor",
            "[[div_ class=\"a\"]]\n[[div class=\"b\"]]\n[[span_ class=\"s\"]]x[[/span]]\n[[a_ href=\"/y\"]]y[[/a]]\n[[/div]]\n[[/div]]",
            91,
        ),
        (
            "i244-div-dotall-span-only",
            "[[div_ class=\"a\"]]\n[[div class=\"b\"]]\n[[span_ class=\"s\"]]x[[/span]]\n[[/div]]\n[[/div]]",
            67,
        ),
    ] {
        let mut source = raw_source.to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let pairs = crate::parsing::parser::block_pairs::compute_wikidot_block_pairs(
            tokenization.tokens(),
            &source,
            &page_info,
        );
        assert_eq!(pairs.pairs().len(), 1, "{id}");
        assert_eq!(pairs.pairs()[0].head_byte, 0, "{id}");
        assert_eq!(pairs.pairs()[0].closer_byte, first_closer_byte, "{id}");
    }
}

#[test]
fn wikidot_refcorr150_div_closer_budget_and_double_close() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let cases = [
        (
            "i280-live-witness-scored-div-anchor-double-close",
            "[[div_ id=\"u-x1\"]]\n\n[[a_ href=\"http://example.com\"]]c\n[[/a]]\n[[/div]][[/div]]\nd\n[[/div]]",
            "<div id=\"u-x1\">d</div>",
        ),
        (
            "i280-scored-div-anchor-single-close-before-body",
            "[[div_ class=\"box\"]]\n[[a_ href=\"http://example.com\"]]c[[/a]]\n[[/div]]\nbody\n[[/div]]",
            "<div class=\"box\">body</div>",
        ),
        (
            "ctrl-i280-refcorr123-nested-empty-div",
            "[[div class=\"a\"]]\n[[div class=\"b\"]][[/div]]\n[[/div]]",
            "<div class=\"a\"><div class=\"b\"></div></div>",
        ),
        (
            "ctrl-i280-no-trailing-close-div",
            "[[div_ id=\"u-x1\"]]\n\n[[a_ href=\"http://example.com\"]]c\n[[/a]]\n[[/div]][[/div]]\nd",
            "<p>[[div_ id=&quot;u-x1&quot;]]<a href=\"http://example.com\">c</a>[[/div]][[/div]]<br />\nd</p>",
        ),
        (
            "ctrl-i280-nested-scored-div-sufficient-closer-budget",
            "[[div class=\"outer\"]]\n[[div_ id=\"u-x1\"]]\n[[a_ href=\"http://example.com\"]]c[[/a]]\n[[/div]]\nd\n[[/div]]\n[[/div]]",
            "<div class=\"outer\"><div id=\"u-x1\">d</div></div>",
        ),
    ];
    for (id, raw_source, expected) in cases {
        let mut source = raw_source.to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(html, expected, "{id}");
    }

    // Verify block_pairs accepts top-level #280 cases and pairs them with
    // the downstream [[/div]], while rejecting the control with no trailing
    // closer and preserving #244 nested-div protection.
    for (id, raw_source, expected_pairs) in [
        (
            "i280-live-witness-scored-div-anchor-double-close",
            "[[div_ id=\"u-x1\"]]\n\n[[a_ href=\"http://example.com\"]]c\n[[/a]]\n[[/div]][[/div]]\nd\n[[/div]]",
            vec![(0usize, 80usize)],
        ),
        (
            "i280-scored-div-anchor-single-close-before-body",
            "[[div_ class=\"box\"]]\n[[a_ href=\"http://example.com\"]]c[[/a]]\n[[/div]]\nbody\n[[/div]]",
            vec![(0usize, 75usize)],
        ),
        (
            "ctrl-i280-no-trailing-close-div",
            "[[div_ id=\"u-x1\"]]\n\n[[a_ href=\"http://example.com\"]]c\n[[/a]]\n[[/div]][[/div]]\nd",
            vec![],
        ),
        (
            "ctrl-i280-refcorr137-nested-div-dotall-span-anchor",
            "[[div_ class=\"a\"]]\n[[div class=\"b\"]]\n[[span_ class=\"s\"]]x[[/span]]\n[[a_ href=\"/y\"]]y[[/a]]\n[[/div]]\n[[/div]]",
            vec![(0usize, 91usize)],
        ),
    ] {
        let mut source = raw_source.to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let pairs = crate::parsing::parser::block_pairs::compute_wikidot_block_pairs(
            tokenization.tokens(),
            &source,
            &page_info,
        );
        let actual: Vec<(usize, usize)> = pairs
            .pairs()
            .iter()
            .map(|pair| (pair.head_byte, pair.closer_byte))
            .collect();
        assert_eq!(actual, expected_pairs, "{id}");
    }
}

fn render_wikidot(source: &str) -> String {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut text = source.to_string();
    crate::preprocess(&mut text);
    let tokenization = crate::tokenize(&text);
    let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn wikidot_refcorr357_cj04_scored_div_anchor_before_note() {
    let source = concat!(
        "[[DIV_ class=\"u1\"]]\n",
        "  [!-- uc --]\n",
        "[[A href=\"http://example.com/u1\"]]\n",
        "upper1 [[A href=\"http://example.com/u2\"]]in[[/a]] tail\n",
        "[[/a]]\n",
        "[[NoTe]]\n",
        "mixed note\n",
        "[[/note]]\n",
        "[[/div]]",
    );
    assert_eq!(
        render_wikidot(source),
        "<div class=\"u1\"><a href=\"http://example.com/u1\"><br />\nupper1</a> <a href=\"http://example.com/u2\">in</a> tail<br />\n<div class=\"wiki-note\"><p>mixed note</p></div></div>",
    );
}

#[test]
fn wikidot_refcorr362_nested_empty_divs_in_id_span_and_raw_empty_div() {
    assert_eq!(
        render_wikidot(
            "[[span id=\"item\"]]x[[div]]\n[[div]]\n[[/div]]\n[[/div]]y[[/span]]"
        ),
        "<span id=\"u-item\">x</span><div><span id=\"u-item\"></span><div><span id=\"u-item\"></span></div></div><span id=\"u-item\">y</span>",
    );
    assert_eq!(
        render_wikidot(
            "[[span id=\"nest\"]]x[[div]]\n[[div]]\n[[div]]\n[[/div]]\n[[/div]]\n[[/div]]z[[/span]]"
        ),
        "<span id=\"u-nest\">x</span><div><span id=\"u-nest\"></span><div><span id=\"u-nest\"></span><div><span id=\"u-nest\"></span></div></div></div><span id=\"u-nest\">z</span>",
    );
    assert_eq!(
        render_wikidot("[[span class=\"outer\"]]A[[div]]\n@@@@\n[[/div]]B[[/span]]"),
        "<span class=\"outer\">A</span>B",
    );
    assert_eq!(
        render_wikidot(
            "[[span class=\"item\"]]x[[div]]\n[[div]]\n@@@@\n[[/div]]\n[[/div]]y[[/span]]"
        ),
        "<span class=\"item\">x</span>y",
    );
}

// The table-backed walk in `DivSpendsCloseTable::walk` must agree with the
// original byte-by-byte walk on every input and starting position. The
// reference below is that original walk, kept verbatim for the comparison.
#[cfg(test)]
fn spends_close_reference_walk(source: &str, head_end: usize) -> bool {
    use super::{ScoredConstruct, line_opener_is_attributed};
    let bytes = source.as_bytes();
    let mut index = head_end;
    let mut inner_open = 0usize;
    let mut spent_inner_close = false;
    let mut line_start = true;
    while index < bytes.len() {
        if line_start && let Some(next) = line_opener_is_attributed(bytes, index) {
            inner_open += 1;
            index = next;
            line_start = false;
            continue;
        }
        if ScoredConstruct::Div
            .match_closer_at(source, index)
            .is_some()
        {
            if inner_open == 0 {
                return false;
            }
            inner_open -= 1;
            spent_inner_close = true;
            index += 8;
            continue;
        }
        line_start = bytes[index] == b'\n';
        index += 1;
    }
    inner_open > 0 || spent_inner_close
}

#[test]
fn div_spends_close_table_walk_matches_reference_walk() {
    use super::DivSpendsCloseTable;
    let sources = [
        "",
        "[[div]]\n",
        "[[div]]\n[[div]]\n",
        "[[/div]]",
        "x[[/div]]y",
        "[[div class=\"a\"]] tail\n",
        "[[div class=\"a\"]] tail\n[[/div]]\n",
        "[[div class=\"a\"]] tail\n[[div class=\"b\"]] more\n[[/div]]\n",
        "[[div class=\"a\"]] tail\n[[div class=\"b\"]] more\n[[/div]]\n[[/div]]\n",
        "[[div class=\"a\"]]\n[[/div]]\n[[div class=\"b\"]] tail\n",
        "  [[div class=\"a\"]] tail\n[[/div]]",
        "\t[[div\tclass=\"a\"]] tail\n\n[[/div]]",
        "[[div]]x[[/div]]\n[[div class=\"a\"]] tail\n",
        "[[div class=\"a\"]] [[div class=\"b\"]] tail\n[[/div]]\n",
        "[[DIV CLASS=\"a\"]] tail\n[[/DIV]]\n",
        "[[div class=\"a\"]] tail\r\n[[/div]]\r\n",
        // A bare carriage return ends the opener line for the attributed
        // check but is not a line break for the walk, so the closer after
        // it is spent against the inner open before any newline.
        "[[div class=\"a\"]] tail\r[[/div]]\n",
        "[[div class=\"a\"]] tail\n[[/div]] trailing [[div class=\"b\"]] more\n",
        "[[div class=\"a[[/div]]\"]] tail\n",
        "prose\n[[div class=\"a\"]] tail\nmore prose\n[[/div]]\n[[div]]\n",
        "[[div class=\"a\"]] tail",
        "[[div class=\"a\"]",
        "[[div class=\"a\"]] tail\n[[div class=\"b\"]] more\n",
        "a\nb\n[[div class=\"x\"]] t\n[[/div]]\n[[/div]]\n",
        "[[div_ class=\"a\"]] tail\n[[/div]]\n",
        "[[div class=\"a\"]]tail\n[[/div]]\n",
        "[[div class=\"a\"]] \n[[/div]]\n",
        "[[div class=\"a\"]] tail\n[[/div]]\n[[/div]]\n[[div class=\"b\"]] x\n",
    ];
    for source in sources {
        let table = DivSpendsCloseTable::build(source);
        for head_end in 0..=source.len() {
            if !source.is_char_boundary(head_end) {
                continue;
            }
            assert_eq!(
                table.walk(source, head_end),
                spends_close_reference_walk(source, head_end),
                "source {source:?} head_end {head_end}",
            );
        }
    }
    // The storm shape: thousands of bare openers, no closers anywhere.
    let storm = "[[div]]\n".repeat(300);
    let table = DivSpendsCloseTable::build(&storm);
    for head_end in (0..=storm.len()).step_by(8) {
        assert_eq!(
            table.walk(&storm, head_end),
            spends_close_reference_walk(&storm, head_end),
            "storm head_end {head_end}",
        );
    }
}
#[test]
fn flat_div_rejected_speculative_parse_collects_footnotes_once() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    // Rejected shape: [nested div, heading, plain footnote] inside a scored
    // flat div. The speculative gather reaches the footnote but rejects the
    // body shape, so the real parse must still collect each footnote once.
    // Accepted shape: [paragraph, heading, nested div with footnote] commits
    // through the speculative path; footnotes must likewise appear once.
    for (id, raw_source) in [
        (
            "rejected",
            "[[div_ class=\"outer\"]]\n[[div_ class=\"t\"]]\n++* head\n[[/div]]\n[[div class=\"c\"]]\ntext[[footnote]]n1[[/footnote]]\n[[/div]]\n[[/div]]\nafter[[footnote]]n2[[/footnote]]",
        ),
        (
            "accepted",
            "[[div_ class=\"outer\"]]\npara\n++* head\n[[div class=\"c\"]]\ntext[[footnote]]n1[[/footnote]]\n[[/div]]\n[[/div]]\nafter[[footnote]]n2[[/footnote]]",
        ),
    ] {
        let mut source = raw_source.to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        assert_eq!(tree.footnotes.len(), 2, "{id}: {raw_source}");
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(html.contains("footnote-1"), "{id}: {html}");
        assert!(html.contains("footnote-2"), "{id}: {html}");
        assert!(!html.contains("footnote-3"), "{id}: {html}");
    }
}

#[test]
fn module_body_is_opaque_to_div_pairing() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let cases = [
        (
            "comment-inside-module-body-does-not-eat-div-closes",
            "[[div]]\n[[div_]]\n[[module ListPages]]\n[[div]]\n[!-- y --]\n[[/div]]\n[[/module]]\n[[/div]]\n\n[!-- x --]\n\n[[/div]]",
            "<div><div><p>TODO: module ListPages</p></div></div>",
        ),
        (
            "scored-div-around-module-with-unclosed-div",
            "[[div]]\n[[div_]]\n[[module ListPages]]\n[[div]]\n[[/module]]\n[[/div]]\n[[/div]]",
            "<div><div><p>TODO: module ListPages</p></div></div>",
        ),
        (
            "scored-div-without-close-scans-past-module-body",
            "[[div_]]\n[[module ListPages]]\n[[div]]\n[[/module]]\n",
            "<p>[[div_]]</p><p>TODO: module ListPages</p>",
        ),
        (
            "unclosed-div-inside-module-body-does-not-steal-closer",
            "[[module ListPages]]\n[[div]]\n[[/module]]\n[[div]]\n[[div]]\n[[div style=\"font-size: 90%;\"]]\n[[/div]]\n[[/div]]\n[[/div]]\n",
            "<p>TODO: module ListPages</p><div><div><div style=\"font-size: 90%;\"></div></div></div>",
        ),
    ];
    for (id, raw_source, expected) in cases {
        let mut source = raw_source.to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(html, expected, "{id}");
    }

    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let mut source =
        "[[div]]\n[[module ListPages]]\n[[div]]\n[[/module]]\n[[/div]]".to_owned();
    crate::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = crate::tokenize(&source);
    let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert!(html.contains("module ListPages"), "{html}");
}

#[test]
fn scored_div_with_comment_inside_list_pages_body_keeps_its_closer() {
    // Reduced from en/fragment:peppo-card-collection: a comment inside a
    // ListPages body is literal-region text, so comment consumption during
    // the scored-div closer scan must stop at that comment's own closer
    // instead of swallowing through the standalone comment after the div.
    let html = render_wikidot(concat!(
        "[[div]]\n",
        "[[div_]]\n",
        "[[module ListPages]]\n",
        "[[div]]\n",
        "[!-- a --]\n",
        "[[/div]]\n",
        "[[/module]]\n",
        "[[/div]]\n",
        "\n",
        "[!-- x --]\n",
        "\n",
        "[[div_]]\n",
        "y\n",
        "[[/div]]\n",
        "[[/div]]\n",
    ));
    assert_eq!(
        html,
        "<div><div><p>TODO: module ListPages</p></div><div>y</div></div>",
    );
}

#[test]
fn scored_div_with_comment_in_module_body_div_head_keeps_its_closer() {
    // The en/fragment:peppo-card-collection shape itself: div tags inside a
    // ListPages body are template text, so the scored-div closer scan must
    // not count them, and a comment inside such a div head must not make
    // the scan jump to a later standalone comment.
    let html = render_wikidot(concat!(
        "[[div class=\"card-box\"]]\n",
        "\n",
        "[[div_ class=\"card\"]]\n",
        "\n",
        "[[module ListPages fullname=\"x\" category=\"*\"]]\n",
        "[[div class=\"floater\"]]\n",
        "[[div class=\"[!-- --]pic [!----]\"]]\n",
        "body\n",
        "[[/div]]\n",
        "[[/div]]\n",
        "[[/module]]\n",
        "[[/div]]\n",
        "\n",
        "[!-- bookmark --]\n",
        "\n",
        "[[div_ class=\"card\"]]\n",
        "y\n",
        "[[/div]]\n",
        "[[/div]]\n",
    ));
    assert_eq!(
        html,
        "<div class=\"card-box\"><div class=\"card\"><p>TODO: module ListPages</p></div><div class=\"card\">y</div></div>",
    );
}
