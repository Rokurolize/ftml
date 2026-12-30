/*
 * parsing/rule/impls/block/blocks/list/tests.rs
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

use super::*;
use crate::data::PageInfo;
use crate::layout::Layout;
use crate::render::{Render, html::HtmlRender};
use crate::settings::{WikitextMode, WikitextSettings};

fn render_wikidot(input: &str) -> String {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut input = input.to_owned();
    crate::preprocess_for_layout(&mut input, settings.layout);
    let tokenization = crate::tokenize(&input);
    let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn scored_span_that_closes_at_list_end_has_no_following_separator() {
    assert_eq!(
        render_wikidot("[[ul]][[li]]a\n[[span_]]b[[/li]][[/ul]][[/span]]"),
        "<ul>\n<li>a<span>b</span></li>\n</ul>"
    );
    assert_eq!(
        render_wikidot("[[ul]][[li]]a\n||[[span_]]||[[/li]][[/ul]][[/span]]"),
        "<ul>\n<li>a<br />\n||<span>||</span></li>\n</ul>"
    );
}

#[test]
fn blank_run_edge_controls_which_mid_runs_stay_bare() {
    let source = "first\n\nmiddle\n\nlast";

    let run_edge = |edge| {
        let mut pending = vec![
            Element::Text(Cow::Borrowed(&source[..5])),
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&source[7..13])),
            Element::LineBreak,
            Element::Text(Cow::Borrowed(&source[15..])),
        ];
        wikidot_assemble_blank_runs(source, &mut pending, edge);
        pending
    };

    let first_bare = run_edge(BareRunEdge::First);
    assert!(matches!(first_bare[0], Element::Text(_)));
    assert!(matches!(
        first_bare.last(),
        Some(Element::Container(c)) if c.ctype() == ContainerType::Paragraph
    ));

    let last_bare = run_edge(BareRunEdge::Last);
    assert!(matches!(
        &last_bare[0],
        Element::Container(c) if c.ctype() == ContainerType::Paragraph
    ));
    assert!(matches!(last_bare.last(), Some(Element::Text(_))));

    let both_bare = run_edge(BareRunEdge::Both);
    assert!(matches!(both_bare[0], Element::Text(_)));
    assert!(
        matches!(both_bare[1], Element::Container(ref c) if c.ctype() == ContainerType::Paragraph)
    );
    assert!(matches!(both_bare.last(), Some(Element::Text(_))));
}

#[test]
fn utf8_multibyte_list_helpers_do_not_panic() {
    let bib_prefix = "あいうえおかきx";
    assert!(
        find_adjacent_preceding_bibliography_values(bib_prefix, bib_prefix.len())
            .is_none()
    );

    let inputs = [
        // Multibyte prefix landing mid-char at len - 10 ([[/table]]) and len - 17 ([[/bibliography]])
        "あいうえおかきx\n[[ul]]\n[[li]]項目[[/li]]\n[[/ul]]",
        "日本語テスト—境界\n[[ol]]\n[[li]]一番[[/li]]\n[[/ol]]",
        // Post-table unclosed list tail with multibyte line landing mid-char at len - 7 ([[/li]])
        "[[table]][[row]][[cell]][[ul]][[li]]A[[/cell]][[/row]][[/table]]\n[[ul]]\nあいうx\n[[/ul]]",
        "😀😀😀x\n[[ul]]\n[[li]]😀[[/li]]\n[[/ul]]",
    ];
    for input in inputs {
        let html = render_wikidot(input);
        assert!(!html.is_empty(), "expected non-empty HTML for: {input}");
    }
}

#[test]
fn crossed_justify_block_does_not_leak_into_later_list() {
    let input = "[[==]]\n[[ol]][[li]]a\n\n[[==]]inner[[/==]]\n\nb[[/li]][[/ol]]\n[[/==]]\n[[ol]][[li]]c\n\nd[[/li]][[/ol]]";
    let html = render_wikidot(input);
    assert_eq!(
        html,
        "<div style=\"text-align: justify;\"><ol>\n<li>a\n<p>[[==]]inner</p>\n</li>\n</ol></div><p>b [[/==]]</p><ol>\n<li>cd</li>\n</ol><br />\n",
    );
}

#[test]
fn trailing_blank_scan_covers_crlf_and_scored_open_shapes() {
    assert!(wikidot_li_has_trailing_blank_line_content(
        "[[/ul]]\n\n\r",
        false
    ));
    assert!(wikidot_trailing_blank_scan_across_list_tags(
        "[[li]]x\r\n\r\ny",
        false
    ));
    assert!(wikidot_trailing_blank_scan_across_list_tags(
        "\r\n[[li]]x\n\ny",
        false
    ));
    assert!(wikidot_trailing_blank_scan_across_list_tags(
        "[[ul_]][[li]]x\n\ny",
        false
    ));
    assert!(wikidot_trailing_blank_scan_across_list_tags(
        "[[ol_]][[li]]x\n\ny",
        false
    ));
    assert!(!wikidot_trailing_blank_scan_across_list_tags(
        "[[li]]x[[/li]][[/ul]]\n\n|| a ||",
        false
    ));
    assert!(!wikidot_trailing_blank_scan_across_list_tags(
        "plain text\n\nmore",
        false
    ));
}

#[test]
fn explicit_list_unterminated_deflist_trailing_break_shapes() {
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]intro\n: q : w[[/li]]\n[[/ul]]\n"),
        "<ul>\n<li>intro<br />\n<dl>\n<dt>q</dt>\n<dd>w</dd>\n</dl>\n</li>\n</ul>"
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]intro\n: q : w\n[[/li]]\n[[/ul]]\n"),
        "<ul>\n<li>intro<br />\n<dl>\n<dt>q</dt>\n<dd>w</dd>\n</dl>\n</li>\n</ul><br />\n"
    );
    let dl = Element::DefinitionList(Vec::new());
    let list = Element::List {
        ltype: ListType::Bullet,
        items: Box::new(vec![ListItem::Elements {
            elements: Box::new(vec![dl]),
            attributes: AttributeMap::new(),
        }]),
        attributes: AttributeMap::new(),
        wikidot_explicit_block: true,
        wikidot_marker_head_spawn: false,
        wikidot_unclosed: false,
    };
    let empty_list = Element::List {
        ltype: ListType::Bullet,
        items: Box::new(Vec::new()),
        attributes: AttributeMap::new(),
        wikidot_explicit_block: true,
        wikidot_marker_head_spawn: false,
        wikidot_unclosed: false,
    };
    assert!(
        !parse::wikidot_explicit_list_ends_with_unterminated_deflist(
            &text!("x"),
            "[[li]]: q : w[[/li]]",
            "\n"
        )
    );
    assert!(
        !parse::wikidot_explicit_list_ends_with_unterminated_deflist(
            &empty_list,
            "[[li]]: q : w[[/li]]",
            "\n"
        )
    );
    assert!(
        !parse::wikidot_explicit_list_ends_with_unterminated_deflist(
            &list,
            "[[li]]: q : w",
            "\n"
        )
    );
    assert!(parse::wikidot_explicit_list_ends_with_unterminated_deflist(
        &list,
        "[[ul]]\n[[li]]a\n: q : w[[/li]]\n[[/ul]]",
        "\n"
    ));
    assert!(
        !parse::wikidot_explicit_list_ends_with_unterminated_deflist(
            &list,
            "[[ul]]\n[[li]]a\n: q : w\n[[/li]]\n[[/ul]]",
            "\n"
        )
    );
    assert!(
        !parse::wikidot_explicit_list_ends_with_unterminated_deflist(
            &list,
            "[[ul]]\n[[li]]a\n: q : w[[/li]]\n[[/ul]]",
            "\nafter"
        )
    );
}
