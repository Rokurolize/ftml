/*
 * conditionals/tests/linear_and_crossing/tests.rs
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
use super::super::lowering;
use super::{parse_and_render_raw, resolve, root};
use crate::layout::Layout;

#[test]
fn crossing_opaque_blocks_never_panic_or_break_out() {
    let cases = [
        "[[html]]\n[[code]]\n%%v%%\n[[/html]]\n[[/code]]",
        "[[html]]\n[[code]]\n%%v%%\n[[/html]]\n[[/code]]\n[[/html]]",
        "[[code]]\n[[html]]\n%%v%%\n[[/code]]\n[[/html]]",
        "[[html]]\n[[form]]\n%%v%%\n[[/html]]\n[[/form]]",
        "[[html]]\n[[form]]\n%%v%%\n[[/html]]\n[[/form]]\n[[/html]]",
        "[[form]]\n[[code]]\n%%v%%\n[[/form]]\n[[/code]]",
        "[[form]]\n[[code]]\n%%v%%\n[[/form]]\n[[/code]]\n[[/form]]",
        "[[math]]\n[[code]]\n%%v%%\n[[/math]]\n[[/code]]",
        "[[math]]\n[[code]]\n%%v%%\n[[/math]]\n[[/code]]\n[[/math]]",
        "[[math]]\n[[html]]\n%%v%%\n[[/math]]\n[[/html]]",
        "[[math]]\n[[form]]\n%%v%%\n[[/math]]\n[[/form]]",
        "[[embed]]\n[[code]]\n%%v%%\n[[/embed]]\n[[/code]]",
        "[[embed]]\n[[html]]\n%%v%%\n[[/embed]]\n[[/html]]",
        "[!-- {$a}]\n[!-- {$b}]\n[[code]]\n%%v%%\n--]\n[[/code]]",
        "[!-- {$a}]\n[!-- {$b}]\n[[code]]\n%%v%%\n--]\n[[/code]]\n--]",
        "[!-- {$a}]\n[!-- {$b}]\n[[html]]\n%%v%%\n--]\n[[/html]]",
        "[[form]]\n[[html]]\n%%v%%\n[[/form]]\n[[/html]]\n[[/form]]",
        "[[form]]\n[[bibliography]]\n[[html]]\n%%v%%\n[[/html]]\n[[/bibliography]]\n[[/form]]\n[[html]]\n[[/html]]",
        "[[form]]\n[[/form]]\n[[code]]\n[[html]]\n%%v%%\n[[/code]]\n[[/html]]\n[[math]]\n[[/math]]",
        "[[form]]\n[[/form]]\n[[/footnote]] [[html]]\n%%v%%\n[[/html]]\n[[math]]\n[[/math]]",
        "[[form]]\n[[/form]]\n[[/footnote [[html]]\n%%v%%\n[[/html]]\n[[math]]\n[[/math]]",
        "[[form]]\n[[/form]]\n[[html]]\n[[/html]]\n[[math]]\n[[/math]]\n[[code]]\n[[/code]]",
        "[[form]]\n[[/form]]\n[[bibliography]]\n[[html]]\n%%v%%\n[[/html]]\n[[/bibliography]]\n[[math]]\n[[/math]]",
        "[[form]]\n[[/form]]\n[[html]]\n[[/html]]\n[!-- --]\n%%v%%",
        "[[form]]\n[[/form]]\n[[html]]\n[[/html]]\n[!-- unclosed\n%%v%%",
        "[[form]]\n[[code]]\n[[/code]]\n[[/form]]\n[[html]]\n%%v%%\n[[/html]]\n[[math]]\n[[/math]]",
        "[[code]]\n[[raw]]\n[[/code]]\n[[raw]]\n%%v%%\n[[/raw]]",
        "[[html \n[[html \n%%v%%",
        "[[math a]]%%v%%[[/math]][[math b]][[/math]]",
        "[[math a]] [[math b]]\n%%v%%[[/math]]",
        "[[math a\nb]]\n[[math c]]\n[[/math]]%%v%%",
        "[[math a=\"unclosed]]\n%%v%%\n[[/math]]",
        "  [[form]] \n%%v%%\n[[/form]]",
        "  [[form]] x\n%%v%%\n[[/form]]",
    ];
    let payloads = [
        "x",
        "[[/code]]\n[[module Rate]]",
        "[[/html]]\n[[module Rate]]",
        "--][[module Rate]]",
    ];

    for template in cases {
        for value in payloads {
            let source = root(template)
                .substitute_row_values(&[("v", value)], 512)
                .unwrap();
            let output = resolve(&source);
            let _ = output.wikitext_for_parse();
            for layout in [Layout::Wikidot, Layout::Wikijump] {
                let _ = output.wikitext_for_parse_for_layout(layout);
                let (lowered, text, _, html) =
                    parse_and_render_raw(&source, layout, true);
                assert!(
                    !html.contains("page-rate-widget-box"),
                    "{layout:?} {template:?} {value:?}: {lowered:?} -> {text:?} -> {html:?}"
                );
            }
        }
    }
}

#[test]
fn opaque_lowering_scales_linearly_on_adversarial_inputs() {
    let n = 4096;
    let inputs = [
        format!("{}[[/html]]%%v%%", "[[html \n".repeat(n)),
        format!("{}[[/math]]%%v%%", "[[math \n".repeat(n)),
        format!(
            "{}{}]]\n%%v%%\n[[/math]]",
            "[[math ".repeat(n),
            "\u{3000} ".repeat(n),
        ),
        format!("[!-- {} %%v%% --]", "``'x ".repeat(n)),
        format!("{}[[/code]]%%v%%", "[[code \n".repeat(n)),
        format!("{}]] [[html]]%%v%%[[/html]]", "[[/footnote ".repeat(n)),
        format!("[[html]]\nx\n[[/html]]\n{}%%v%%", "[[html]]\n".repeat(n)),
        format!(
            "[[html]]\n@@\n[[/html]]\n@@\n{}%%v%%\n[[/html]]",
            "x\n".repeat(n)
        ),
        format!(
            "[!--\n[[html]]\n--]\n[[math]]\n{}%%v%%\n[[/math]]\n[[/html]]",
            "x\n".repeat(n)
        ),
        format!(
            "[[footnote]]see [[math]]{}%%v%%[[/footnote]]\n[[/math]]",
            "x".repeat(n)
        ),
        format!("[[math]]\nx\n[[/math]]\n{}%%v%%", "[[math]]\n".repeat(n)),
        format!("[[embed]]\nx\n[[/embed]]\n{}%%v%%", "[[embed]]\n".repeat(n)),
        format!("[[form]]\nx\n[[/form]]\n{}%%v%%", "[[form]]\n".repeat(n)),
        format!("[[code]]\nx\n[[/code]]\n{}%%v%%", "[[code]]\n".repeat(n)),
        format!("[[raw]]\nx\n[[/raw]]\n{}%%v%%", "[[raw]]\n".repeat(n)),
        format!("[!-- --]\n{}%%v%%", "@<".repeat(n)),
        format!("[!-- --]\n{}%%v%%", "@@".repeat(n)),
        format!("[!-- --]\n@@{}%%v%%", "@<".repeat(n)),
        format!("[!-- --]\n@@a{}%%v%%", "@".repeat(n)),
    ];

    for input in &inputs {
        let source = root(input)
            .substitute_row_values(&[("v", "x")], input.len() + 64)
            .unwrap();
        let output = resolve(&source);
        let bound = input.len() * 16 + 1024;
        for layout in [Layout::Wikidot, Layout::Wikijump] {
            lowering::reset_scan_steps();
            let _ = output.wikitext_for_parse_for_layout(layout);
            let steps = lowering::scan_steps();
            assert!(
                steps <= bound,
                "{layout:?} len={} steps={steps} bound={bound} prefix={:?}",
                input.len(),
                &input[..input.len().min(40)]
            );
        }
    }
}
