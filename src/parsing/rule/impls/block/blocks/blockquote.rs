/*
 * parsing/rule/impls/block/blocks/blockquote.rs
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

pub const BLOCK_BLOCKQUOTE: BlockRule = BlockRule {
    kind: BlockKind::Blockquote,
    name: "block-blockquote",
    accepts_names: &["blockquote", "quote"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines_outside_body: true,
    parse_fn,
};

fn parse_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    _opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Parsing blockquote block (in-head {in_head})");
    assert!(!flag_star, "Blockquote doesn't allow star flag");
    assert!(!flag_score, "Blockquote doesn't allow score flag");
    assert_block_name(&BLOCK_BLOCKQUOTE, name);

    let arguments = parser.get_head_map(&BLOCK_BLOCKQUOTE, in_head)?;

    let (elements, errors, _) = parser.get_body_elements(&BLOCK_BLOCKQUOTE, true)?.into();

    let element = Element::Container(Box::new(Container::new(
        ContainerType::Blockquote,
        elements,
        arguments.to_attribute_map(parser.settings()),
    )));

    ok!(element, errors)
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn render_wikidot(source: &str) -> String {
        let mut text = source.to_string();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        crate::preprocess(&mut text);
        let tokenization = crate::tokenize(&text);
        let info = PageInfo::dummy();
        let (tree, _) = crate::parse(&tokenization, &info, &settings).into();
        HtmlRender.render(&tree, &info, &settings).body
    }

    #[test]
    fn wikidot_refcorr169_nested_blockquote_ul_stepdown() {
        let cases = [
            (
                "i344-w55-s3-min-02-nested-bq-ul-blank-stepdown",
                ">> [[ul]]\n>> [[li]]a[[/li]]\n>> [[/ul]]\n>\n> b",
                "<blockquote><blockquote><ul>\n<li>a</li>\n</ul></blockquote><p>b</p></blockquote>",
            ),
            (
                "i344-w56-s4-var-nested-bq-ul-direct-stepdown",
                ">> [[ul]]\n>> [[li]]a[[/li]]\n>> [[/ul]]\n> b",
                "<blockquote><blockquote><ul>\n<li>a</li>\n</ul></blockquote><p>b</p></blockquote>",
            ),
            (
                "ctrl-i344-nested-bq-ul-eof",
                ">> [[ul]]\n>> [[li]]a[[/li]]\n>> [[/ul]]",
                "<blockquote><blockquote><ul>\n<li>a</li>\n</ul><br /></blockquote></blockquote>",
            ),
        ];
        for (name, source, expected) in cases {
            assert_eq!(render_wikidot(source), expected, "{name}");
        }
    }
}
