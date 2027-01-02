/*
 * conditionals/tests/controls.rs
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
use super::{parse_and_render, root};
use crate::layout::Layout;

#[test]
fn tab_cr_and_undecodable_controls_preserve_parity_without_entity_leaks() {
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        for (template, value, authored) in [
            ("@<%%v%%>@", "\t", "@<\t>@"),
            ("@<a%%v%%b>@", "\t", "@<a\tb>@"),
            ("@@%%v%%@@", "\t", "@@\t@@"),
            (
                "@<%%v%%[[module Rate]]>@",
                "\x00",
                "@<\x00[[module Rate]]>@",
            ),
            (
                "@<%%v%%[[module Rate]]>@",
                "\x01\x0b\x7f\u{80}",
                "@<\x01\x0b\x7f\u{80}[[module Rate]]>@",
            ),
            (
                "@@%%v%%[[module Rate]]@@",
                "\x00\x01\x0b\x7f\u{80}",
                "@@\x00\x01\x0b\x7f\u{80}[[module Rate]]@@",
            ),
            (
                "@@%%v%%[[module Rate]]@@",
                "@\x01\x0b\x7f\u{80}",
                "@@@\x01\x0b\x7f\u{80}[[module Rate]]@@",
            ),
            ("@@<%%v%%>@@", "\x1f", "@@<\x1f>@@"),
        ] {
            let source = root(template)
                .substitute_row_values(&[("v", value)], 256)
                .unwrap();
            let (lowered, text, plain, html) = parse_and_render(&source, layout);
            let (_, _, expected_plain, expected_html) =
                parse_and_render(&root(authored), layout);
            assert!(
                !html.contains("page-rate-widget-box") && !html.contains("&amp;#"),
                "{layout:?} {template:?} {value:?}: {lowered:?} -> {text:?} -> {html:?}"
            );
            assert_eq!(
                plain, expected_plain,
                "{layout:?} {template:?} {value:?}: {lowered:?} -> {text:?}"
            );
            assert_eq!(
                html, expected_html,
                "{layout:?} {template:?} {value:?}: {lowered:?} -> {text:?}"
            );
        }

        for (
            template,
            value,
            wikidot_plain,
            wikidot_html,
            wikijump_plain,
            wikijump_html,
        ) in [
            (
                "@<%%v%%>@",
                "\r",
                "",
                "",
                "",
                "<p><span class=\"wj-raw\">\n</span></p>",
            ),
            (
                "@<a%%v%%b[[module Rate]]>@",
                "\r\n",
                "a\0b[[module Rate]]",
                "<p><span style=\"white-space: pre-wrap;\">a b[[module&#32;Rate]]</span></p>",
                "a\nb[[module Rate]]",
                "<p><span class=\"wj-raw\">a\nb[[module Rate]]</span></p>",
            ),
            (
                "@@%%v%%[[module Rate]]@@",
                "\r",
                "[[module Rate]]",
                "<p><span style=\"white-space: pre-wrap;\">[[module&#32;Rate]]</span></p>",
                "[[module Rate]]",
                "<p><span class=\"wj-raw\">\n[[module Rate]]</span></p>",
            ),
            (
                "%%v%%",
                "\t\r\n\x01\x0b\x7f\u{80}",
                "    \0\x7f\u{80}",
                "<p><span style=\"white-space: pre-wrap;\">&#32;&#32;&#32;&#32; \x7f\u{80}</span></p>",
                "    \n\x01\x0b\x7f\u{80}",
                "<p><span class=\"wj-raw\">    \n\x01\x0b\x7f\u{80}</span></p>",
            ),
            (
                "@<%%v%%>@",
                "\x1f",
                "",
                "",
                "\x1f",
                "<p><span class=\"wj-raw\">\x1f</span></p>",
            ),
            (
                "@<a%%v%%b>@",
                "\x1f\x1f",
                "ab",
                "<p><span style=\"white-space: pre-wrap;\">ab</span></p>",
                "a\x1f\x1fb",
                "<p><span class=\"wj-raw\">a\x1f\x1fb</span></p>",
            ),
            (
                "%%v%%@%%w%%@@z@@",
                "\x1f\x1f",
                "@z",
                "<p>@<span style=\"white-space: pre-wrap;\">z</span></p>",
                "\x1f\x1f @ \x1f\x1fz",
                "<p><span class=\"wj-raw\">\x1f\x1f</span> @ <span class=\"wj-raw\">\x1f\x1f</span><span class=\"wj-raw\">z</span></p>",
            ),
        ] {
            let source = root(template)
                .substitute_row_values(&[("v", value), ("w", value)], 256)
                .unwrap();
            let (lowered, text, plain, html) = parse_and_render(&source, layout);
            assert!(
                !html.contains("page-rate-widget-box")
                    && !html.contains("&amp;#13;")
                    && !html.contains("&amp;#31;")
                    && !html.contains("&amp;#1;")
                    && !html.contains("&amp;#127;")
                    && !html.contains("&amp;#128;"),
                "{layout:?} {template:?} {value:?}: {lowered:?} -> {text:?} -> {html:?}"
            );
            let (expected_plain, expected_html) = match layout {
                Layout::Wikidot => (wikidot_plain, wikidot_html),
                Layout::Wikijump => (wikijump_plain, wikijump_html),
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
    }
}

#[test]
fn typography_sentinels_never_activate_modules_or_rewrite_to_guillemets() {
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        for sentinel in '\u{fdd0}'..='\u{fddb}' {
            let value = sentinel.to_string();
            for template in ["@<%%v%%[[module Rate]]>@", "@@%%v%%[[module Rate]]@@"] {
                let source = root(template)
                    .substitute_row_values(&[("v", &value)], 256)
                    .unwrap();
                let (lowered, text, plain, html) = parse_and_render(&source, layout);
                assert!(
                    !html.contains("page-rate-widget-box"),
                    "{layout:?} {template:?} U+{:04X}: {lowered:?} -> {text:?} -> {html:?}",
                    u32::from(sentinel),
                );
                assert!(
                    !html.contains("&amp;#649"),
                    "{layout:?} {template:?} U+{:04X}: {html:?}",
                    u32::from(sentinel),
                );
                assert!(
                    !plain.contains("<<") && !plain.contains(">>"),
                    "{layout:?} {template:?} U+{:04X}: {plain:?}",
                    u32::from(sentinel),
                );
                assert!(
                    plain.ends_with("[[module Rate]]"),
                    "{layout:?} {template:?} U+{:04X}: {plain:?}",
                    u32::from(sentinel),
                );
            }
        }

        for (
            template,
            value,
            wikidot_plain,
            wikidot_html,
            wikijump_plain,
            wikijump_html,
        ) in [
            (
                "@@%%v%%[[module Rate]]@@",
                "\u{fdd0}",
                "\u{ab}[[module Rate]]",
                "<p><span style=\"white-space: pre-wrap;\">\u{fdd0}[[module&#32;Rate]]</span></p>",
                "\u{ab}[[module Rate]]",
                "<p><span class=\"wj-raw\">\u{fdd0}[[module Rate]]</span></p>",
            ),
            (
                "@@a@%%v%%[[module Rate]]@@",
                "\u{fdd0}x>@",
                "a@\u{ab}x>@[[module Rate]]",
                "<p><span style=\"white-space: pre-wrap;\">a@\u{fdd0}x&gt;@[[module&#32;Rate]]</span></p>",
                "a@\u{ab}x>@[[module Rate]]",
                "<p><span class=\"wj-raw\">a@\u{fdd0}x&gt;@[[module Rate]]</span></p>",
            ),
            (
                "@<%%v%%[[module Rate]]>@",
                "\u{fdd1}@",
                "\u{bb}@[[module Rate]]",
                "<p><span style=\"white-space: pre-wrap;\">\u{fdd1}@[[module&#32;Rate]]</span></p>",
                "\u{bb}@[[module Rate]]",
                "<p><span class=\"wj-raw\">\u{fdd1}@[[module Rate]]</span></p>",
            ),
            (
                "@@%%v%%[[module Rate]]@@",
                "\u{fdd5}",
                "\u{fdd5}[[module Rate]]",
                "<p><span style=\"white-space: pre-wrap;\">\u{fdd5}[[module&#32;Rate]]</span></p>",
                "\u{fdd5}[[module Rate]]",
                "<p><span class=\"wj-raw\">\u{fdd5}[[module Rate]]</span></p>",
            ),
            (
                "@@%%v%%[[module Rate]]@@",
                "\u{fffd}",
                "\u{fffd}[[module Rate]]",
                "<p><span style=\"white-space: pre-wrap;\">\u{fffd}[[module&#32;Rate]]</span></p>",
                "\u{fffd}[[module Rate]]",
                "<p><span class=\"wj-raw\">\u{fffd}[[module Rate]]</span></p>",
            ),
        ] {
            let source = root(template)
                .substitute_row_values(&[("v", value)], 256)
                .unwrap();
            let (lowered, text, plain, html) = parse_and_render(&source, layout);
            assert!(
                !html.contains("page-rate-widget-box"),
                "{layout:?} {template:?}: {lowered:?} -> {text:?} -> {html:?}"
            );
            let (expected_plain, expected_html) = match layout {
                Layout::Wikidot => (wikidot_plain, wikidot_html),
                Layout::Wikijump => (wikijump_plain, wikijump_html),
            };
            assert_eq!(
                plain, expected_plain,
                "{layout:?} {template:?}: {lowered:?}"
            );
            assert_eq!(html, expected_html, "{layout:?} {template:?}: {lowered:?}");
        }
    }
}

#[test]
fn double_at_raw_breakers_on_control_characters_stay_literal() {
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        let source = root("@@%%v%%[[module Rate]]@@")
            .substitute_row_values(&[("v", "a\nb\rc\x1fd@@\n@")], 256)
            .unwrap();
        let (lowered, text, plain, html) = parse_and_render(&source, layout);
        assert!(!lowered.contains('\0'), "{layout:?}: {lowered:?}");
        assert!(
            !html.contains("&amp;#13;") && !html.contains("&amp;#31;"),
            "{layout:?}: {lowered:?} -> {html:?}"
        );
        assert!(
            plain.contains("d@@"),
            "{layout:?}: {lowered:?} -> {text:?} -> {plain:?}"
        );
        assert!(plain.contains("[[module Rate]]"), "{layout:?}: {plain:?}");
        assert!(
            !html.contains("page-rate-widget-box"),
            "{layout:?}: {html:?}"
        );
    }
}
