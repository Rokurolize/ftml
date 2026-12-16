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
