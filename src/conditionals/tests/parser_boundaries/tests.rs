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
use super::{parse_and_render, parse_and_render_raw, parse_tree_raw, resolve, root};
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
fn rejected_math_and_kept_comments_do_not_expose_scalar_block_syntax() {
    for (template, value) in [
        (
            "[[math]]\n%%v%%\n[[/math]]",
            "\\include{x}\n[[module Rate]]",
        ),
        (
            "[[math]]\n%%v%%\n[[/math]]\n[[/bold]]",
            "[[bold]]\n[[module Rate]]",
        ),
        (
            "[[math]]\n[[bold]]\n%%v%%\n[[/math]]\n[[/ bold ]]",
            "[[module Rate]]",
        ),
        (
            "[[math]]\n[[bold]]\n%%v%%\n[[/math]]\n[[/bold ]]",
            "[[module Rate]]",
        ),
        (
            "[!-- @@x@@\n[[code]]\n--]\n%%v%%\n[[/code]]",
            "[[module Rate]]",
        ),
        (
            "[!-- @@x@@\n[[html]]\n--]\n%%v%%\n[[/html]]",
            "[[module Rate]]",
        ),
    ] {
        let source = root(template)
            .substitute_row_values(&[("v", value)], 1024)
            .unwrap();
        let (_, _, _, html) = if template.contains("[[/bold")
            || template.contains("[[/ bold")
            || template.contains("[!--")
        {
            parse_and_render_raw(&source, Layout::Wikidot, true)
        } else {
            parse_and_render(&source, Layout::Wikidot)
        };
        assert!(!html.contains("page-rate-widget-box"), "{template}: {html}");
    }
}

#[test]
fn rejected_math_scanning_scales_linearly() {
    use super::super::lowering;

    let mut bold_index = 0;
    let mut suffix_cache = None;
    for _ in 0..2 {
        assert!(!lowering::rejected_wikidot_math(
            "x",
            "[[/italic]][[/bold]]",
            0..1,
            0,
            &[(11, 20)],
            &mut bold_index,
            &mut suffix_cache,
        ));
    }

    for source in [
        "[[math]]\nx\n[[/math]]\n[[/italic]]",
        "[[math]]\nx\n[[/math]]\n[[/italic]]\n[[/bold]]",
    ] {
        let composed = resolve(&root(source));
        let lowered = composed
            .wikitext_for_parse_for_layout(Layout::Wikidot)
            .into_owned();
        assert!(lowered.contains("[[math]]\nx\n[[/math]]"));
    }

    let measure = |count: usize| {
        let template = "[[math]]\n%%v%%\n[[/math]]\n".repeat(count);
        let source = root(&template)
            .substitute_row_values(&[("v", "\\include{x}")], count * 64)
            .unwrap();
        let output = resolve(&source);
        lowering::reset_scan_steps();
        output.wikitext_for_parse_for_layout(Layout::Wikidot);
        lowering::scan_steps()
    };

    let small = measure(64);
    let large = measure(128);
    assert!(large <= small * 3, "small={small}, large={large}");
}

#[test]
fn kept_comment_raw_span_scanning_scales_linearly() {
    use super::super::lowering;

    let measure = |count: usize| {
        let template = "[!-- @@x@@ %%v%% --]\n".repeat(count);
        let source = root(&template)
            .substitute_row_values(&[("v", "[[module Rate]]")], count * 64)
            .unwrap();
        let output = resolve(&source);
        lowering::reset_scan_steps();
        output.wikitext_for_parse_for_layout(Layout::Wikidot);
        lowering::scan_steps()
    };

    let small = measure(64);
    let large = measure(128);
    assert!(large <= small * 3, "small={small}, large={large}");
}

#[test]
fn active_rate_module_sets_the_rendered_module_marker() {
    let (_, _, _, html) = parse_and_render(&root("[[module Rate]]"), Layout::Wikidot);
    assert!(html.contains("page-rate-widget-box"), "{html}");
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
