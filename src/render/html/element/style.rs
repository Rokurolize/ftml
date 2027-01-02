/*
 * render/html/element/style.rs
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

use super::prelude::*;

pub fn render_style(ctx: &mut HtmlContext, input_css: &str) {
    let minify = ctx.settings().minify_css;
    // lightningcss enables error_recovery and leaves analyze_dependencies/css_modules off,
    // so cached_style_css cannot fail when writing into a String.
    let output_css =
        ftml_render::style::cached_style_css(input_css, minify, ctx.info().site.as_ref())
            .expect("style CSS rendering cannot fail with error recovery enabled");
    ctx.add_style(output_css);
}

#[cfg(test)]
mod tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{Element, SyntaxTree};
    use ftml_render::style::{
        clear_style_css_cache, render_uncached_style_css, style_css_cache_len,
    };

    #[test]
    fn style_css_neutralizes_html_raw_text_terminators() {
        let input =
            r#"#some-data::after { content: "</style><script>alert(2)</script>" }"#;
        let output = render_uncached_style_css(input, true).expect("valid CSS");

        assert!(!output.contains("</"), "{output}");
        assert!(output.contains(r"\3c/style>"), "{output}");
        assert!(output.contains(r"\3c/script>"), "{output}");

        let tree = SyntaxTree {
            elements: vec![Element::Style(cow!(input))],
            ..SyntaxTree::default()
        };
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let rendered = HtmlRender.render(&tree, &page_info, &settings);

        assert!(rendered.body.is_empty());
        assert_eq!(rendered.styles, vec![output]);
    }

    #[test]
    fn style_css_cache_separates_rendering_sites() {
        clear_style_css_cache();

        let tree = SyntaxTree {
            elements: vec![Element::Style(cow!("body { color: red; }"))],
            ..SyntaxTree::default()
        };
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut first_page = PageInfo::dummy();
        first_page.site = cow!("site-a");
        let mut second_page = PageInfo::dummy();
        second_page.site = cow!("site-b");

        HtmlRender.render(&tree, &first_page, &settings);
        HtmlRender.render(&tree, &second_page, &settings);

        assert_eq!(style_css_cache_len(), 2);
        clear_style_css_cache();
    }
}
