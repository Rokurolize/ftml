/*
 * conditionals/tests/parser_boundaries/tests.rs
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
use super::{parse_and_render, parse_and_render_raw, parse_tree_raw, root};
use crate::{layout::Layout, tree::Element};

#[test]
fn literal_body_closers_follow_each_layouts_parser() {
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        for name in ["html", "math", "embed"] {
            let template = format!("[[{name}]]\n@@[[/{name}]] @@\n%%v%%\n[[/{name}]]");
            let source = root(&template)
                .substitute_row_values(&[("v", "**marker**")], 256)
                .unwrap();
            let (lowered, _, _, html) = parse_and_render_raw(&source, layout, true);
            assert!(
                !html.contains("<strong>marker</strong>"),
                "{layout:?} {name}: {html}"
            );
            if layout == Layout::Wikidot && name == "math" {
                assert!(lowered.contains("**marker**"), "{lowered}");
            } else {
                assert!(
                    !lowered.contains("**marker**"),
                    "{layout:?} {name}: {lowered}"
                );
            }
        }
    }
}

#[test]
fn footnote_math_requires_a_compatible_closer() {
    for template in [
        "[[footnote]][[math]]%%v%%\n[[/math]][[/footnote]]",
        "[[footnote]]\n[[math]]%%v%%\n[[/math]][[/footnote]]",
        "[[footnote]][[math]]%%v%%[[/MATH]][[/FOOTNOTE]]\n[[/math]]",
    ] {
        let source = root(template)
            .substitute_row_values(&[("v", "**marker**")], 256)
            .unwrap();
        let (lowered, _, _, html) = parse_and_render_raw(&source, Layout::Wikidot, true);
        assert!(!lowered.contains("**marker**"), "{lowered}");
        assert!(!html.contains("<strong>marker</strong>"), "{html}");
    }

    for template in [
        "[[footnote]]\n[[math]]%%v%%\n[[/math]]\n[[/footnote]]",
        "[[footnote]]\n[[math]]%%v%%\n[[/math]][[/footnote]]\n[[/math]]",
    ] {
        let source = root(template)
            .substitute_row_values(&[("v", "x+1")], 256)
            .unwrap();
        let (lowered, _, tree, _, html) = parse_tree_raw(&source, Layout::Wikidot, true);
        assert!(lowered.contains("[[math]]x+1"), "{lowered}");
        if template.ends_with("[[/footnote]]") {
            let latex =
                tree.footnotes
                    .iter()
                    .flatten()
                    .find_map(|element| match element {
                        Element::Math(math) => Some(math.latex_source.as_ref()),
                        _ => None,
                    });
            assert_eq!(latex, Some("x+1"), "{html}");
        }
    }
}

#[test]
fn comments_with_kept_raw_escapes_encode_scalars() {
    for escape in ["@@x@@", "@<x>@", "``x``"] {
        for template in [
            format!("[!-- {escape} %%v%% --]"),
            format!("[!-- {{$outer}}]\n[!-- {{$inner}}]\n{escape} %%v%%\n--]"),
        ] {
            let source = root(&template)
                .substitute_row_values(&[("v", "**marker**")], 256)
                .unwrap();
            let (lowered, _, _, html) = parse_and_render(&source, Layout::Wikidot);
            if template.contains("{$outer}") {
                assert!(lowered.contains("&#42;"), "{lowered}");
            }
            assert!(!lowered.contains("**marker**"), "{lowered}");
            assert!(!html.contains("<strong>marker</strong>"), "{html}");
        }
    }
}

#[test]
fn comment_escape_detection_matches_preprocessor_boundaries() {
    for (comment, has_escape) in [
        ("[!-- @@@@ --]", false),
        ("[!-- @@open --]", false),
        ("[!-- @<open --]", false),
        ("[!-- ``` --]", false),
        ("[!-- ``a’ব`` --]", false),
        ("[!-- ``a’`` --]", true),
        ("[!-- ``a’b``c`` --]", true),
        ("[!-- @@a\nb@@ --]", true),
    ] {
        assert_eq!(
            crate::preproc::comment_has_raw_escape(comment),
            has_escape,
            "{comment}"
        );
    }
}

#[test]
fn adjacent_comments_ignore_a_stray_earlier_closer() {
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        let source = root(concat!(
            "--]\n",
            "[!-- {$outer}]\n[!-- {$inner}]\n%%v%%\n--]\n",
            "[!-- {$outer}]\n[!-- {$inner}]\n%%v%%\n--]\n",
            "visible",
        ))
        .substitute_row_values(&[("v", "hidden")], 256)
        .unwrap();
        let (lowered, _, plain, html) = parse_and_render(&source, layout);
        assert_eq!(lowered.matches("\nhidden\n").count(), 2, "{lowered}");
        assert!(
            plain.contains("visible") && !html.contains("hidden"),
            "{html}"
        );
    }
}
