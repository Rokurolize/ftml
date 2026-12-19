/*
 * feature_contract.rs
 *
 * ftml-render - HTML, CSS, MathML, and syntax-highlight rendering helpers for FTML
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

use ftml_render::highlight::{highlight_code, is_highlighted_language};

#[test]
fn highlight_surface_is_unconditional() {
    assert!(!is_highlighted_language(""));
    assert_eq!(highlight_code("not-a-real-language", "body"), None);
}

#[cfg(feature = "html")]
#[test]
fn html_feature_exposes_style_rendering() {
    let output =
        ftml_render::style::render_uncached_style_css("a { color: red; }", false);
    assert!(output.is_some());
}

#[cfg(feature = "mathml")]
#[test]
fn mathml_feature_exposes_latex_conversion() {
    fn escape(out: &mut String, text: &str) {
        out.push_str(text);
    }

    let output = ftml_render::math::render_latex_to_mathml(
        "x",
        ftml_render::math::DisplayStyle::Inline,
        escape,
    );
    let mathml = output.expect("a single variable converts");
    assert!(mathml.contains("<math"));
}
