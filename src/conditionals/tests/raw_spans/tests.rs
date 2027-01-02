/*
 * conditionals/tests/raw_spans.rs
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
use super::{parse_and_render, parse_and_render_raw, resolve, root};
use crate::layout::Layout;

#[test]
fn authored_raw_spans_keep_substituted_scalars_as_literal_data() {
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        for (template, value, expected) in [
            ("@<%%v%%[[module Rate]]>@", "x", "x[[module Rate]]"),
            (
                "@<%%v%%[[module Rate]]>@",
                ">@[[module Rate]]",
                ">@[[module Rate]][[module Rate]]",
            ),
            ("@<%%v%%[[module Rate]]>@", "@<", "@<[[module Rate]]"),
            ("@<%%v%%[[module Rate]]>@", "&amp;", "&amp;[[module Rate]]"),
            (
                "@<%%v%%[[module Rate]]>@",
                "[[/code]]日本語>@テスト",
                "[[/code]]日本語>@テスト[[module Rate]]",
            ),
            ("@@%%v%%[[module Rate]]@@", "x", "x[[module Rate]]"),
            ("@@%%v%%[[module Rate]]@@", "@", "@[[module Rate]]"),
            ("@@%%v%%[[module Rate]]@@", "@x", "@x[[module Rate]]"),
            ("@@%%v%%[[module Rate]]@@", "a@b", "a@b[[module Rate]]"),
            (
                "@@%%v%%[[module Rate]]@@",
                "@@[[module Rate]]",
                "@@[[module Rate]][[module Rate]]",
            ),
            ("@@%%v%%[[module Rate]]@@", "@<x>@", "@<x>@[[module Rate]]"),
            (
                "@@%%v%%[[module Rate]]@@",
                "[[/code]]日本語@@テスト>@漢字",
                "[[/code]]日本語@@テスト>@漢字[[module Rate]]",
            ),
            ("@@%%v%%@@", "@", "@"),
            ("@@%%v%%@@", "a@", "a@"),
            ("@@ %%v%%@@", "@", " @"),
            ("@@%%v%%@@@", "a@", "a@@"),
            ("@<x>@@@%%v%%[[module Rate]]@@", "@", "x@[[module Rate]]"),
        ] {
            let source = root(template)
                .substitute_row_values(&[("v", value)], 256)
                .unwrap();
            let (lowered, text, plain, html) = parse_and_render(&source, layout);
            assert!(
                !lowered.contains('\0'),
                "{layout:?} {template:?} {value:?}: unexpected NUL in {lowered:?}"
            );
            assert_eq!(
                plain, expected,
                "{layout:?} {template:?} {value:?}: {lowered:?} -> {text:?}"
            );
            assert!(
                !html.contains("page-rate-widget-box"),
                "{layout:?} {template:?} {value:?}: {html:?}"
            );
        }
    }
}

#[test]
fn adjacent_and_nested_raw_spans_lower_without_nul_or_breakout() {
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        for (template, v, w, expected) in [
            ("%%v%%@<%%w%%>@", "x", "y", "xy"),
            ("%%v%%@@%%w%%@@", "x", "y", "xy"),
            ("@<%%v%%>@@@%%w%%@@", "a", "b", "ab"),
            ("@@%%v%%@@@<%%w%%>@", "a@", "b", "a@b"),
            ("@@%%v%%@@ @@%%w%%@@", "a", "b", "a b"),
            ("@<%%v%%>@ @<%%w%%>@", "a", "b", "a b"),
        ] {
            let source = root(template)
                .substitute_row_values(&[("v", v), ("w", w)], 256)
                .unwrap();
            let (lowered, text, plain, html) = parse_and_render(&source, layout);
            assert!(
                !lowered.contains('\0'),
                "{layout:?} {template:?} {v:?} {w:?}: {lowered:?}"
            );
            assert_eq!(
                plain, expected,
                "{layout:?} {template:?} {v:?} {w:?}: {lowered:?} -> {text:?}"
            );
            assert!(
                !html.contains("page-rate-widget-box"),
                "{layout:?} {template:?} {v:?} {w:?}: {html:?}"
            );
        }

        for (
            template,
            value,
            expected_plain_wikidot,
            expected_html_wikidot,
            expected_plain_wikijump,
            expected_html_wikijump,
        ) in [
            (
                "@@a@<%%v%%>@[[module Rate]]@@",
                "x",
                "",
                "",
                "a@<x>@[[module Rate]]",
                "<p><span class=\"wj-raw\">a@&lt;x&gt;@[[module Rate]]</span></p>",
            ),
            (
                "@@a@<%%v%%>@[[module Rate]]@@",
                "[[module Rate]]",
                "",
                "",
                "a@<[[module Rate]]>@[[module Rate]]",
                "<p><span class=\"wj-raw\">a@&lt;[[module Rate]]&gt;@[[module Rate]]</span></p>",
            ),
            (
                "@@a@<%%v%%>@[[module Rate]]@@",
                ">@",
                "a@<>@>@[[module Rate]]",
                "<p><span style=\"white-space: pre-wrap;\">a@&lt;&gt;@&gt;@[[module&#32;Rate]]</span></p>",
                "a@<>@>@[[module Rate]]",
                "<p><span class=\"wj-raw\">a@&lt;&gt;@&gt;@[[module Rate]]</span></p>",
            ),
            (
                "@@a@<%%v%%>@[[module Rate]]@@",
                "@@",
                "a@<@@>@[[module Rate]]",
                "<p><span style=\"white-space: pre-wrap;\">a@&lt;@@&gt;@[[module&#32;Rate]]</span></p>",
                "a@<@@>@[[module Rate]]",
                "<p><span class=\"wj-raw\">a@&lt;@@&gt;@[[module Rate]]</span></p>",
            ),
            (
                "@@a@<%%v%%>@[[module Rate]]@@",
                "&amp;@",
                "a@<&amp;@>@[[module Rate]]",
                "<p><span style=\"white-space: pre-wrap;\">a@&lt;&amp;amp;@&gt;@[[module&#32;Rate]]</span></p>",
                "a@<&amp;@>@[[module Rate]]",
                "<p><span class=\"wj-raw\">a@&lt;&amp;amp;@&gt;@[[module Rate]]</span></p>",
            ),
            (
                "@@a@<x>@%%v%%@@",
                "@",
                "a@<x>@@",
                "<p><span style=\"white-space: pre-wrap;\">a@&lt;x&gt;@@</span></p>",
                "a@<x>@@",
                "<p><span class=\"wj-raw\">a@&lt;x&gt;@@</span></p>",
            ),
            (
                "@@%%v%%@<z>@w@@",
                "@",
                "@@<z>@w",
                "<p><span style=\"white-space: pre-wrap;\">@@&lt;z&gt;@w</span></p>",
                "@@<z>@w",
                "<p><span class=\"wj-raw\">@@&lt;z&gt;@w</span></p>",
            ),
            (
                "@@@%%v%%@@",
                "@",
                "@@",
                "<p><span style=\"white-space: pre-wrap;\">@@</span></p>",
                "@@",
                "<p><span class=\"wj-raw\">@@</span></p>",
            ),
            (
                "@@x@%%v%%@@",
                "@",
                "x@@",
                "<p><span style=\"white-space: pre-wrap;\">x@@</span></p>",
                "x@@",
                "<p><span class=\"wj-raw\">x@@</span></p>",
            ),
            (
                "@@%%v%%\n@@b",
                "@",
                "@ b",
                "<p><span style=\"white-space: pre-wrap;\">@</span> b</p>",
                "@ b",
                "<p><span class=\"wj-raw\">@</span> b</p>",
            ),
        ] {
            let source = root(template)
                .substitute_row_values(&[("v", value)], 256)
                .unwrap();
            let (lowered, text, plain, html) = parse_and_render(&source, layout);
            assert!(
                !lowered.contains('\0'),
                "{layout:?} {template:?} {value:?}: {lowered:?}"
            );
            assert!(
                !html.contains("page-rate-widget-box"),
                "{layout:?} {template:?} {value:?}: {lowered:?} -> {text:?} -> {html:?}"
            );
            let (expected_plain, expected_html) = match layout {
                Layout::Wikidot => (expected_plain_wikidot, expected_html_wikidot),
                Layout::Wikijump => (expected_plain_wikijump, expected_html_wikijump),
            };
            assert_eq!(
                plain, expected_plain,
                "{layout:?} {template:?} {value:?}: {lowered:?} -> {text:?}"
            );
            assert_eq!(
                html, expected_html,
                "{layout:?} {template:?} {value:?}: {lowered:?} -> {text:?}"
            );
        }

        let trailing_double = root("@@%%v%%@@@@b@@")
            .substitute_row_values(&[("v", "@")], 256)
            .unwrap();
        let (lowered, text, plain, html) =
            parse_and_render_raw(&trailing_double, layout, true);
        assert!(!lowered.contains('\0'), "{layout:?}: {lowered:?}");
        assert_eq!(plain, "@@@b@@", "{layout:?}: {lowered:?} -> {text:?}");
        let expected_html = match layout {
            Layout::Wikidot => {
                "<p><span style=\"white-space: pre-wrap;\">@</span>@@b@@</p>"
            }
            Layout::Wikijump => "<p><span class=\"wj-raw\">@</span>@@b@@</p>",
        };
        assert_eq!(html, expected_html, "{layout:?}: {lowered:?} -> {text:?}");
    }
    let non_raw = root("%%v%%@")
        .substitute_row_values(&[("v", "x")], 256)
        .unwrap();
    assert_eq!(resolve(&non_raw).wikitext_for_parse(), "@<&#120;>@\0@");

    for layout in [Layout::Wikidot, Layout::Wikijump] {
        for (value, wikidot_plain, wikidot_html, wikijump_plain, wikijump_html) in [
            (
                "x",
                "@x@@",
                "<p>@<span style=\"white-space: pre-wrap;\">x</span>@@</p>",
                "@ x @@",
                "<p>@ <span class=\"wj-raw\">x</span> @@</p>",
            ),
            (
                "[[module Rate]]",
                "@[[module Rate]]@@",
                "<p>@<span style=\"white-space: pre-wrap;\">[[module&#32;Rate]]</span>@@</p>",
                "@ [[module Rate]] @@",
                "<p>@ <span class=\"wj-raw\">[[module Rate]]</span> @@</p>",
            ),
        ] {
            let source = root("@@@@@%%v%%@@")
                .substitute_row_values(&[("v", value)], 256)
                .unwrap();
            let (lowered, text, plain, html) =
                parse_and_render_raw(&source, layout, true);
            assert!(
                !html.contains("page-rate-widget-box"),
                "{layout:?} {value:?}: {lowered:?} -> {html:?}"
            );
            let (expected_plain, expected_html) = match layout {
                Layout::Wikidot => (wikidot_plain, wikidot_html),
                Layout::Wikijump => (wikijump_plain, wikijump_html),
            };
            assert_eq!(
                plain, expected_plain,
                "{layout:?} {value:?}: {lowered:?} -> {text:?}"
            );
            assert_eq!(
                html, expected_html,
                "{layout:?} {value:?}: {lowered:?} -> {text:?}"
            );
        }
    }
}
