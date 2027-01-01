/*
 * conditionals/tests/opaque_blocks/tests.rs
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
use crate::layout::Layout;
use crate::tree::Element;

#[test]
fn raw_spans_do_not_close_enclosing_opaque_blocks() {
    let cases = [
        (
            "[[html]]\n@@\n[[/html]]\n@@\n%%v%%\n[[/html]]",
            Layout::Wikidot,
        ),
        (
            "[[html]]\n@@\n[[/html]]\n@@\n%%v%%\n[[/html]]",
            Layout::Wikijump,
        ),
        ("[[html]]\n@<[[/html]]>@\n%%v%%\n[[/html]]", Layout::Wikidot),
        (
            "[[math]]\n@@\n[[/math]]\n@@\n%%v%%\n[[/math]]",
            Layout::Wikidot,
        ),
        (
            "[[math]]\n@@\n[[/math]]\n@@\n%%v%%\n[[/math]]",
            Layout::Wikijump,
        ),
        (
            "[[embed]]\n@@\n[[/embed]]\n@@\n%%v%%\n[[/embed]]",
            Layout::Wikidot,
        ),
    ];
    for (template, layout) in cases {
        let source = root(template)
            .substitute_row_values(&[("v", "[[module Rate]]")], 512)
            .unwrap();
        let (lowered, _, _, html) = parse_and_render_raw(&source, layout, true);
        assert!(lowered.contains("[[/"), "{layout:?}: {lowered:?}");
        assert!(
            !html.contains("page-rate-widget-box"),
            "{layout:?}: {html:?}"
        );
    }
}

#[test]
fn rejected_midline_footnote_math_keeps_replacement_as_prose() {
    let source = root("[[footnote]]see [[math]]%%v%%[[/footnote]]\n[[/math]]")
        .substitute_row_values(&[("v", "[[module Rate]]")], 512)
        .unwrap();
    let (lowered, _, _, html) = parse_and_render_raw(&source, Layout::Wikidot, true);
    assert!(
        lowered.contains("@<&#91;&#91;&#109;&#111;&#100;&#117;&#108;&#101;&#32;&#82;&#97;&#116;&#101;&#93;&#93;>@"),
        "{lowered:?}"
    );
    assert!(!html.contains("page-rate-widget-box"), "{html:?}");
}

#[test]
fn comment_hidden_html_opener_does_not_claim_later_math_closer() {
    let source = root(
        "[!--\n[[html\n class=\"box\"]]\n--]\n[[math]]\n%%v%%\n[[/math]]\n[[/html]]",
    )
    .substitute_row_values(&[("v", "x+1")], 512)
    .unwrap();
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        let (_, _, tree, _, html) = parse_tree_raw(&source, layout, true);
        let latex = tree.elements.iter().find_map(|element| match element {
            Element::Math(math) => Some(math.latex_source.as_ref()),
            _ => None,
        });
        assert_eq!(latex, Some("x+1"), "{layout:?}: {html:?}");
    }
}

#[test]
fn opaque_blocks_preserve_inner_raw_text_and_block_breakouts() {
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        let code = root("[[code]]\n@<%%v%%>@\n[[/code]]")
            .substitute_row_values(&[("v", "x")], 256)
            .unwrap();
        let (lowered, _, plain, html) = parse_and_render(&code, layout);
        assert_eq!(lowered, "[[code]]\n@<x>@\n[[/code]]");
        assert_eq!(plain, "@<x>@", "{layout:?}");
        assert!(
            html.contains("<code>@&lt;x&gt;@</code>"),
            "{layout:?}: {html:?}"
        );

        let raw = root("[[raw]]\n@<%%v%%>@\n[[/raw]]")
            .substitute_row_values(&[("v", "x")], 256)
            .unwrap();
        let (lowered, _, plain, html) =
            parse_and_render_raw(&raw, layout, layout == Layout::Wikidot);
        assert_eq!(lowered, "[[raw]]\n@<x>@\n[[/raw]]");
        match layout {
            Layout::Wikidot => {
                assert_eq!(plain, "[[raw]]\nx\n[[/raw]]");
                assert_eq!(
                    html,
                    "<p>[[raw]]<br />\n<span style=\"white-space: pre-wrap;\">x</span><br />\n[[/raw]]</p>"
                );
            }
            Layout::Wikijump => {
                assert_eq!(plain, "@<x>@");
                assert_eq!(html, "<p><span class=\"wj-raw\">@&lt;x&gt;@</span></p>");
            }
        }

        let html_block = root("[[html class=\"box\"]]\n@<%%v%%>@\n[[/html]]")
            .substitute_row_values(&[("v", "x")], 256)
            .unwrap();
        let (lowered, _, plain, html) = parse_and_render(&html_block, layout);
        assert_eq!(lowered, "[[html class=\"box\"]]\n@<x>@\n[[/html]]");
        assert_eq!(plain, "");
        assert!(
            !html.contains("&#120;") && !html.contains("&amp;#120;"),
            "{layout:?}: {html:?}"
        );

        let form = root("[[form]]\n@<%%v%%>@\n[[/form]]")
            .substitute_row_values(&[("v", "x")], 256)
            .unwrap();
        let (lowered, _, plain, html) = parse_and_render(&form, layout);
        assert_eq!(lowered, "[[form]]\n@<x>@\n[[/form]]");
        assert_eq!(plain, "[[form]]\n@<x>@\n[[/form]]", "{layout:?}");
        assert!(
            html.contains("@&lt;x&gt;@") && !html.contains("&#120;"),
            "{layout:?}: {html:?}"
        );

        let comment = root("[!-- {$outer}]\n[!-- {$inner}]\n@<%%v%%>@\n--]")
            .substitute_row_values(&[("v", "x")], 256)
            .unwrap();
        let (lowered, _, plain, html) = parse_and_render(&comment, layout);
        assert_eq!(lowered, "[!-- {$outer}]\n[!-- {$inner}]\n@<x>@\n--]");
        assert_eq!(plain, "", "{layout:?}");
        assert_eq!(html, "", "{layout:?}");

        for (template, value) in [
            (
                "[[code]]\n@@%%v%%@@\n[[/code]]",
                "[[/code]]\n[[module Rate]]",
            ),
            ("[[code]]\n[[/co%%v%%]]\n[[/code]]", "de"),
            ("[[code]]\n[[/co%%v%%[[/code]]", "de"),
            ("[[raw]]\n@<%%v%%>@\n[[/raw]]", "[[/raw]][[module Rate]]"),
            ("[[raw]]\n@@%%v%%@@\n[[/raw]]", "[[/raw]][[module Rate]]"),
            ("[[raw]]\n@<%%v%%>@\n[[/raw]]", ">@[[module Rate]]"),
            (
                "[[html]]\n@@%%v%%@@\n[[/html]]",
                "[[/html]]\n[[module Rate]]",
            ),
            ("[[form]]\n%%v%%\n[[/form]]", "\n[[/form]]\n[[module Rate]]"),
            (
                "[!-- {$outer}]\n[!-- {$inner}]\n@@%%v%%@@\n--]",
                "--][[module Rate]]",
            ),
        ] {
            let source = root(template)
                .substitute_row_values(&[("v", value)], 256)
                .unwrap();
            let allow_errors =
                layout == Layout::Wikidot && template.starts_with("[[raw]]");
            let (lowered, text, _, html) =
                parse_and_render_raw(&source, layout, allow_errors);
            assert!(
                !html.contains("page-rate-widget-box"),
                "{layout:?} {template:?} {value:?}: {lowered:?} -> {text:?} -> {html:?}"
            );
        }
    }
}

#[test]
fn opaque_block_scanner_handles_nested_and_edge_delimiters() {
    for (template, value, expected_contains) in [
        (
            "[[bibliography]]\n[[html]]\n@<%%v%%>@\n[[/html]]\n[[/bibliography]]",
            ">@",
            "@<&#62;&#64;>@",
        ),
        ("[[htmlx]]\n@<%%v%%>@\n[[/html]]", ">@", "@<&#62;&#64;>@"),
        ("[[html a]b]]\n@<%%v%%>@\n[[/html]]", ">@", "@<&#62;&#64;>@"),
        (
            "[[form]] extra\n[[form]] \na\n[[/code]]\n[[/form]]x\n@<%%v%%>@\n[[/form]]",
            "x",
            "@<x>@",
        ),
        ("[[form]]\n@<%%v%%>@", ">@", "@<&#62;&#64;>@"),
        (
            "[[code]]\n--]\n[[/code]]\n[!-- {$a}]\n[!-- {$b}]\n@<%%v%%>@\n--]",
            "x",
            "@<x>@",
        ),
        (
            "[!-- {$a}]\n[!-- {$b}]\n[[code]]\n--]\n[[/code]]\n@<%%v%%>@\n--]",
            "x",
            "@<x>@",
        ),
        (
            "@<[!-- %%v%% --]>@ @@[!-- %%v%% --]@@ @@[!-- %%v%%\n@@ [!-- unclosed @<%%v%%>@",
            ">@",
            "&#62;&#64;",
        ),
        (
            "@<unclosed\n[!-- {$a}]\n[!-- {$b}]\n@<%%v%%>@\n--]",
            "x",
            "@<x>@",
        ),
        (
            "@@unclosed\n[!-- {$a}]\n[!-- {$b}]\n@<%%v%%>@\n--]",
            "x",
            "@<x>@",
        ),
        (
            "[[raw ]]\n@<%%v%%>@\n[[/raw]]",
            "[[/ raw]][[module Rate]]",
            "&#91;",
        ),
        (
            "[[code]]\n[[raw]]\n[[/code]]\n[[raw]]\n@<%%v%%>@",
            ">@",
            "@<&#62;&#64;>@",
        ),
        (
            "@@[[raw]]@@ [[other]] [[raw]]\n@<%%v%%>@\n[[/raw]]",
            "x",
            "@<x>@",
        ),
        (
            "@\u{fdd0}%%v%%\u{fdd1}@",
            ">@",
            "@\u{fdd0}&#62;&#64;\u{fdd1}@",
        ),
        (
            "@\u{fdd0}[[html]]\u{fdd1}@\n%%v%%\n[[/html]]",
            "x",
            "@<&#120;>@",
        ),
        ("@@a @<@@>@ b@@ %%v%%", "x", "@<&#120;>@"),
        ("@@a @\u{fdd0}@@\u{fdd1}@ b@@ %%v%%", "x", "@<&#120;>@"),
        ("@<%%v%%>@", "", "@<>@"),
        ("%%v%%", "\r", "@<&#10;>@"),
        ("%%v%%", "\n", "@<&#10;>@"),
        (
            "[[form]]\nx\n[[/form]]\n[[form]]\n@<%%v%%>@",
            ">@",
            "@<&#62;&#64;>@",
        ),
        ("[[code]]\n[[ /%%v%%]]\n[[/code]]", "code", "&#99;"),
        ("[!-- {$a}]\n[!-- {$b}]\n--%%v%%\n--]\n@<eof", "]", "&#93;"),
        (
            "[!-- {$a}]\n[!-- {$b}]\n@<%%v%%>@\n--]\n@@eof",
            "x",
            "@<x>@",
        ),
        (
            "[[raw]]\n@<%%v%%>@\n[[/raw]]\n[[raw]]\n@<%%v%%>@",
            "x",
            "@<x>@",
        ),
        ("@%%v%%", "\x1f", "@\0@<\x1f>@"),
        ("%%v%%a", "x\x1fy", "@<&#120;\x1f&#121;>@a"),
    ] {
        let source = root(template)
            .substitute_row_values(&[("v", value)], 256)
            .unwrap();
        let output = resolve(&source);
        let lowered = output.wikitext_for_parse();
        assert!(
            lowered.contains(expected_contains),
            "{template:?} {value:?}: expected {expected_contains:?} in {lowered:?}"
        );
    }
}

#[test]
fn math_blocks_preserve_latex_source_and_respect_layout_head_rules() {
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        for template in [
            "[[math]]\n%%v%%\n[[/math]]",
            "[[math eq1 type=\"align\"]]\n%%v%%\n[[/math]]",
            "[[math eq1]]\n%%v%%\n[[/math]]",
            "[[math type=\"align\"]]\n%%v%%\n[[/math]]",
        ] {
            let source = root(template)
                .substitute_row_values(&[("v", "x^2")], 256)
                .unwrap();
            let (lowered, _, tree, _, html) = parse_tree_raw(&source, layout, false);
            assert!(
                !lowered.contains("@<&#"),
                "{layout:?} {template:?}: {lowered:?}"
            );
            let latex = tree.elements.iter().find_map(|el| match el {
                Element::Math(math) => Some(math.latex_source.as_ref()),
                _ => None,
            });
            assert_eq!(latex, Some("x^2"), "{layout:?} {template:?}: {html:?}");
        }

        let breakout = root("[[math]]\n%%v%%\n[[/math]]")
            .substitute_row_values(&[("v", "[[/math]]\n[[module Rate]]")], 256)
            .unwrap();
        let (lowered, _, _, html) = parse_and_render_raw(&breakout, layout, true);
        assert!(
            !html.contains("page-rate-widget-box"),
            "{layout:?}: {lowered:?} -> {html:?}"
        );
    }

    for (template, value, wikidot_encoded, wikijump_encoded) in [
        (
            "[[math bad-name]]\n%%v%%\n[[/math]]",
            "[[module Rate]]",
            true,
            false,
        ),
        (
            "[[math a=\"1\"b=\"2\"]]\n%%v%%\n[[/math]]",
            "[[module Rate]]",
            true,
            false,
        ),
        (
            "[[math a=1]]\n%%v%%\n[[/math]]",
            "[[module Rate]]",
            true,
            false,
        ),
        (
            "[[math !bad]]\n%%v%%\n[[/math]]",
            "[[module Rate]]",
            true,
            false,
        ),
        (
            "> [[math]]\n%%v%%\n[[/math]]",
            "[[module Rate]]",
            true,
            false,
        ),
        ("[[math]]%%v%%[[/math]]", "x^2", true, false),
        ("[[math a\nb]]\n%%v%%\n[[/math]]", "x^2", true, true),
    ] {
        let source = root(template)
            .substitute_row_values(&[("v", value)], 256)
            .unwrap();
        let output = resolve(&source);
        let wd = output.wikitext_for_parse();
        let wj = output.wikitext_for_parse_for_layout(Layout::Wikijump);
        assert_eq!(
            wd.contains("@<&#"),
            wikidot_encoded,
            "wikidot {template:?}: {wd:?}"
        );
        assert_eq!(
            wj.contains("@<&#"),
            wikijump_encoded,
            "wikijump {template:?}: {wj:?}"
        );
    }

    let stitched = root("[[math %%v%%]]\n%%w%%\n[[/math]]")
        .substitute_row_values(&[("v", "eq"), ("w", "[[module Rate]]")], 256)
        .unwrap();
    let (_, _, _, html) = parse_and_render_raw(&stitched, Layout::Wikidot, true);
    assert!(!html.contains("page-rate-widget-box"), "{html:?}");
}

#[test]
fn embed_form_and_html_rules_match_target_layout() {
    for (opener, closer) in [
        ("embed", "embed"),
        ("embedvideo", "embedvideo"),
        ("embedaudio", "embedaudio"),
        ("embed", "embedaudio"),
    ] {
        let tpl = format!("[[{opener}]]\n%%v%%\n[[/{closer}]]");
        let lit = root(&tpl)
            .substitute_row_values(&[("v", "x")], 256)
            .unwrap();
        let out = resolve(&lit);
        assert_eq!(
            out.wikitext_for_parse(),
            format!("[[{opener}]]\nx\n[[/{closer}]]")
        );
        assert!(
            out.wikitext_for_parse_for_layout(Layout::Wikijump)
                .contains("@<&#120;>@")
        );

        let brk = root(&tpl)
            .substitute_row_values(&[("v", "[[/embed]]\n[[module Rate]]")], 256)
            .unwrap();
        let (_, _, _, html) = parse_and_render_raw(&brk, Layout::Wikidot, true);
        assert!(!html.contains("page-rate-widget-box"), "{tpl}: {html:?}");
    }

    for (opener, closer) in [("FORM", "FORM"), ("Form", "Form")] {
        let tpl = format!("[[{opener}]]\n%%v%%\n[[/{closer}]]");
        let src = root(&tpl)
            .substitute_row_values(&[("v", "alice")], 256)
            .unwrap();
        let out = resolve(&src);
        assert_eq!(
            out.wikitext_for_parse(),
            format!("[[{opener}]]\nalice\n[[/{closer}]]")
        );
        let (_, _, plain, _) = parse_and_render(&src, Layout::Wikidot);
        assert!(plain.contains("alice"), "{plain:?}");
        assert!(
            out.wikitext_for_parse_for_layout(Layout::Wikijump)
                .contains("@<&#97;")
        );
    }

    let indented = root("  [[form]]\r\n%%v%%\r\n[[/ form ]]")
        .substitute_row_values(&[("v", "alice")], 256)
        .unwrap();
    let out = resolve(&indented);
    assert_eq!(
        out.wikitext_for_parse_for_layout(Layout::Wikijump),
        "  [[form]]\r\nalice\r\n[[/ form ]]"
    );

    let mid_html_mod = root("see [[html]]%%v%%[[/html]]")
        .substitute_row_values(&[("v", "[[module Rate]]")], 256)
        .unwrap();
    let out = resolve(&mid_html_mod);
    assert!(out.wikitext_for_parse().contains("@<&#91;"));
    let (_, _, _, html) = parse_and_render_raw(&mid_html_mod, Layout::Wikidot, true);
    assert!(!html.contains("page-rate-widget-box"), "{html:?}");

    let mid_html_x = root("see [[html]]%%v%%[[/html]]")
        .substitute_row_values(&[("v", "x")], 256)
        .unwrap();
    let out_x = resolve(&mid_html_x);
    assert_eq!(
        out_x.wikitext_for_parse_for_layout(Layout::Wikijump),
        "see [[html]]x[[/html]]"
    );

    let after_fn = root("a[[footnote]]f[[/footnote]] \t[[html]]%%v%%[[/html]]")
        .substitute_row_values(&[("v", "x")], 256)
        .unwrap();
    assert_eq!(
        resolve(&after_fn).wikitext_for_parse(),
        "a[[footnote]]f[[/footnote]] \t[[html]]x[[/html]]"
    );

    let bad_fn = root("a[[/footnote [[html]]%%v%%[[/html]]")
        .substitute_row_values(&[("v", "[[module Rate]]")], 256)
        .unwrap();
    assert!(resolve(&bad_fn).wikitext_for_parse().contains("@<&#91;"));

    let tight_html = root("[[html]]%%v%%[[/html]][[/html]]")
        .substitute_row_values(&[("v", "x")], 256)
        .unwrap();
    assert_eq!(
        resolve(&tight_html).wikitext_for_parse(),
        "[[html]]x[[/html]][[/html]]"
    );
    let wj_mid_code = root("mid [[code]]%%v%%[[/ code ]]")
        .substitute_row_values(&[("v", "x")], 256)
        .unwrap();
    assert_eq!(
        resolve(&wj_mid_code).wikitext_for_parse_for_layout(Layout::Wikijump),
        "mid [[code]]x[[/ code ]]"
    );
    let wj_spaced_math = root("[[math]]\n%%v%%\n[[/ math ]]")
        .substitute_row_values(&[("v", "x^2")], 256)
        .unwrap();
    assert_eq!(
        resolve(&wj_spaced_math).wikitext_for_parse_for_layout(Layout::Wikijump),
        "[[math]]\nx^2\n[[/ math ]]"
    );
    let wj_spaced_raw = root("[[raw]]\n%%v%%\n[[/ raw ]]")
        .substitute_row_values(&[("v", "[[/ raw ]][[module Rate]]")], 256)
        .unwrap();
    assert!(
        resolve(&wj_spaced_raw)
            .wikitext_for_parse_for_layout(Layout::Wikijump)
            .contains("&#91;")
    );
}
