/*
 * parsing/rule/impls/block/blocks/embed_video.rs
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

use super::embed::parse_wikidot_embed_body;
use super::prelude::*;

pub const BLOCK_EMBED_VIDEO: BlockRule = BlockRule {
    kind: BlockKind::EmbedVideo,
    name: "block-embedvideo",
    accepts_names: &["embedvideo"],
    accepts_star: false,
    accepts_score: false,
    accepts_newlines_outside_body: true,
    parse_fn,
};

fn parse_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &str,
    opener_start: usize,
    flag_star: bool,
    flag_score: bool,
    in_head: bool,
) -> ParseResult<'r, 't, Elements<'t>> {
    debug!("Parsing embed-video block (name '{name}', in-head {in_head})");
    assert!(!flag_star, "Embed-video doesn't allow star flag");
    assert!(!flag_score, "Embed-video doesn't allow score flag");
    assert_block_name(&BLOCK_EMBED_VIDEO, name);

    if parser.settings().layout.legacy() {
        return parse_wikidot_embed_body(
            parser,
            &BLOCK_EMBED_VIDEO,
            name,
            opener_start,
            in_head,
        );
    }

    Err(parser.make_err(ParseErrorKind::RuleFailed))
}

#[cfg(test)]
mod targeted_embed_video_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn non_legacy_embed_video_fails() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tokenization = crate::tokenize("[[embedvideo]]x[[/embedvideo]]");
        let (_tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(!errors.is_empty());
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        while parser.current().token != Token::LeftBlock {
            parser.step().expect("left block token");
        }
        let mut probe = parser.clone();
        let result =
            crate::parsing::rule::impls::block::RULE_BLOCK.try_consume(&mut probe);
        assert!(result.is_err());
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let direct = parse_fn(&mut parser, "embedvideo", 0, false, false, true);
        assert!(direct.is_err());
    }
}
