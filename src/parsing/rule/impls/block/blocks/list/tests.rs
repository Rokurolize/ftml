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

#[test]
fn blank_run_plan_covers_joins_drops_and_other_segments() {
    fn describe(segments: &[parse::WikidotBlankSegment<'_>]) -> Vec<String> {
        segments
            .iter()
            .map(|segment| match segment {
                parse::WikidotBlankSegment::Run {
                    elements,
                    blank_before,
                } => format!(
                    "run({:?}, blank={blank_before})",
                    elements
                        .iter()
                        .map(|element| match element {
                            Element::Text(text) => text.as_ref(),
                            Element::LineBreak => "<br>",
                            _ => "<other>",
                        })
                        .collect::<Vec<_>>()
                ),
                parse::WikidotBlankSegment::Other(_) => "other".to_owned(),
            })
            .collect()
    }

    // A single break between texts joins the run; a break cluster in
    // front of a blank-separated text is dropped and flags the next run.
    let source = "alpha\nbeta\n\ngamma";
    let elements = vec![
        Element::Text(Cow::Borrowed(&source[0..5])),
        Element::LineBreak,
        Element::Text(Cow::Borrowed(&source[6..10])),
        Element::LineBreak,
        Element::Text(Cow::Borrowed(&source[12..17])),
    ];
    let plan = parse::wikidot_plan_blank_runs(source, &elements);
    assert_eq!(
        plan,
        vec![
            parse::WikidotBlankSegmentPlan::Run {
                start: 0,
                end: 3,
                blank_before: false,
            },
            parse::WikidotBlankSegmentPlan::Run {
                start: 4,
                end: 5,
                blank_before: true,
            },
        ]
    );
    let segments = parse::wikidot_build_blank_segments(elements, &plan);
    assert_eq!(
        describe(&segments),
        [
            "run([\"alpha\", \"<br>\", \"beta\"], blank=false)",
            "run([\"gamma\"], blank=true)",
        ]
    );

    // A non-paragraph-safe element is its own segment and drops the
    // break cluster in front of it.
    let source = "alpha\n\ngamma";
    let elements = vec![
        Element::Text(Cow::Borrowed(&source[0..5])),
        Element::LineBreak,
        Element::ContentSeparator,
        Element::Text(Cow::Borrowed(&source[7..12])),
    ];
    let plan = parse::wikidot_plan_blank_runs(source, &elements);
    assert_eq!(
        plan,
        vec![
            parse::WikidotBlankSegmentPlan::Run {
                start: 0,
                end: 1,
                blank_before: false,
            },
            parse::WikidotBlankSegmentPlan::Other { index: 2 },
            parse::WikidotBlankSegmentPlan::Run {
                start: 3,
                end: 4,
                blank_before: false,
            },
        ]
    );
    let segments = parse::wikidot_build_blank_segments(elements, &plan);
    assert_eq!(
        describe(&segments),
        [
            "run([\"alpha\"], blank=false)",
            "other",
            "run([\"gamma\"], blank=false)"
        ]
    );

    // A break cluster after an Other segment joins the following run
    // when the next content does not start after a blank line.
    let source = "alpha\n!\nbeta";
    let elements = vec![
        Element::Text(Cow::Borrowed(&source[0..5])),
        Element::LineBreak,
        Element::ContentSeparator,
        Element::LineBreak,
        Element::Text(Cow::Borrowed(&source[8..12])),
    ];
    let plan = parse::wikidot_plan_blank_runs(source, &elements);
    assert_eq!(
        plan,
        vec![
            parse::WikidotBlankSegmentPlan::Run {
                start: 0,
                end: 1,
                blank_before: false,
            },
            parse::WikidotBlankSegmentPlan::Other { index: 2 },
            parse::WikidotBlankSegmentPlan::Run {
                start: 3,
                end: 5,
                blank_before: false,
            },
        ]
    );
    let segments = parse::wikidot_build_blank_segments(elements, &plan);
    assert_eq!(
        describe(&segments),
        [
            "run([\"alpha\"], blank=false)",
            "other",
            "run([\"<br>\", \"beta\"], blank=false)"
        ]
    );

    // Leading and trailing separators belong to no segment, and an
    // all-separator input plans no segments at all.
    let source = "\nalpha\n";
    let elements = vec![
        Element::LineBreak,
        Element::Text(Cow::Borrowed(&source[1..6])),
        Element::LineBreak,
    ];
    assert_eq!(
        parse::wikidot_plan_blank_runs(source, &elements),
        vec![parse::WikidotBlankSegmentPlan::Run {
            start: 1,
            end: 2,
            blank_before: false,
        }]
    );
    assert!(
        parse::wikidot_plan_blank_runs(
            source,
            &[
                Element::LineBreak,
                Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap())
            ]
        )
        .is_empty()
    );
    assert!(parse::wikidot_plan_blank_runs(source, &[]).is_empty());
}

#[test]
fn deflist_blank_after_uses_only_the_line_after_the_last_deflist_line() {
    for (source, expected) in [
        ("", false),
        ("no deflist here", false),
        (": term : def", false),
        (": term : def\n", true),
        (": term : def\ntext", false),
        (": a : b\n\n: c : d\ntext", false),
        (": a : b\ntext\n: c : d\n\n", true),
        (": a : b\r\n\r\nx", true),
        (" : spaced : dl \n \n", true),
    ] {
        assert_eq!(
            parse::wikidot_li_source_has_blank_after_deflist(source),
            expected,
            "{source:?}"
        );
    }
}

#[test]
fn underscore_break_restore_only_fires_before_a_heading_line() {
    fn header() -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Header(crate::tree::Heading {
                level: crate::tree::HeadingLevel::One,
                has_toc: false,
            }),
            vec![Element::Text(Cow::Borrowed("Head"))],
            AttributeMap::new(),
        )))
    }

    // A trailing-underscore line directly before the heading line earns
    // the header a second break.
    let mut elements = vec![
        Element::Text(Cow::Borrowed("foo _")),
        Element::LineBreak,
        header(),
    ];
    parse::restore_wikidot_li_underscore_break_before_heading(
        &mut elements,
        "foo _\n+ Head",
    );
    assert_eq!(elements.len(), 4);
    assert!(matches!(elements[2], Element::LineBreak));

    // Without the underscore line nothing is inserted.
    let mut elements = vec![
        Element::Text(Cow::Borrowed("foo")),
        Element::LineBreak,
        header(),
    ];
    parse::restore_wikidot_li_underscore_break_before_heading(
        &mut elements,
        "foo\n+ Head",
    );
    assert_eq!(elements.len(), 3);

    // A header already preceded by two breaks is not given a third.
    let mut elements = vec![
        Element::Text(Cow::Borrowed("foo _")),
        Element::LineBreak,
        Element::LineBreak,
        header(),
    ];
    parse::restore_wikidot_li_underscore_break_before_heading(
        &mut elements,
        "foo _\n+ Head",
    );
    assert_eq!(elements.len(), 4);
}
