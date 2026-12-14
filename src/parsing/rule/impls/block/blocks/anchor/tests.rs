/*
 * parsing/rule/impls/block/blocks/anchor/tests.rs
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

use crate::data::PageInfo;
use crate::layout::Layout;
use crate::render::Render;
use crate::render::html::HtmlRender;
use crate::settings::{WikitextMode, WikitextSettings};

fn render_with_layout(source: &str, layout: Layout) -> String {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
    let tokenization = crate::tokenize(source);
    let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

fn render(source: &str) -> String {
    render_with_layout(source, Layout::Wikidot)
}

#[test]
fn utf8_multibyte_anchor_helpers_do_not_panic() {
    assert!(!super::lookahead::wikidot_span_contains_named_block_opener(
        "[[ああああああ]]",
        &["div", "note"]
    ));
    assert!(
        !super::lookahead::wikidot_scored_anchor_followed_by_bare_block(
            "[[a_ href=\"#x\"]]link[[/a]]\nあいうえお",
            16
        )
    );
    assert!(!super::lookahead::wikidot_line_starts_block(
        "[[ああああああ]]"
    ));
    assert!(!super::void_body::is_wikidot_single_note_block_body(
        "[[note]]\nあいうえx"
    ));

    let inputs = [
        "あいうx[[a_ href=\"#x\"]]リンク[[/a]]\nあいうえお",
        "[[a_ href=\"#x\"]]\n[[note]]\nあいうえx\n[[/a]]",
        "[[a_ href=\"#x\"]]リンク[[/a]]\n[[ああああああ]]",
        "😀😀x[[a_ href=\"#x\"]]😀😀[[/a]]\n😀😀😀",
    ];
    for input in inputs {
        let html = render(input);
        assert!(
            !html.is_empty(),
            "expected non-empty HTML for UTF-8 input: {input}"
        );
    }
}
