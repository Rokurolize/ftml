/*
 * parsing/rule/impls/block/mod.rs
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

use crate::parsing::Parser;
use crate::parsing::parser::UnquotedListKind;
use crate::parsing::result::ParseResult;
use crate::parsing::rule::{LineRequirement, Rule};
use crate::tree::Elements;
use std::fmt::{self, Debug};

mod argument_value;
mod arguments;
mod kind;
mod mapping;
mod parser;
mod rule;

pub mod blocks;

pub use self::arguments::Arguments;
pub(crate) use self::arguments::retain_wikidot_html_attributes;
pub(crate) use self::kind::BlockKind;
pub(crate) use self::mapping::{
    get_block_rule_with_name, get_block_rule_with_name_for_layout,
};
pub(crate) use self::parser::{
    BlockBodyStart, BlockHeadName, head_seam_forms_block, head_word_never_resolves,
    parse_wikidot_attributes,
};
pub use self::rule::{RULE_BLOCK, RULE_BLOCK_SKIP_NEWLINE, RULE_BLOCK_STAR};
pub(crate) use self::rule::{
    head_word_names_known_block, wikidot_extra_bracket_block_opener,
    wikidot_extra_bracket_single_link,
};

#[derive(Clone)]
pub struct BlockRule {
    kind: BlockKind,

    name: &'static str,

    accepts_names: &'static [&'static str],

    accepts_star: bool,

    accepts_score: bool,

    accepts_newlines_outside_body: bool,

    parse_fn: BlockParseFn,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum ListBlockRuleKind {
    Unordered,
    Ordered,
    Item,
}

impl BlockRule {
    pub(crate) const fn kind(&self) -> BlockKind {
        self.kind
    }

    pub(crate) fn name(&self) -> &'static str {
        self.name
    }

    pub(crate) fn list_rule_kind(&self) -> Option<ListBlockRuleKind> {
        match self.kind {
            BlockKind::ListUnordered => Some(ListBlockRuleKind::Unordered),
            BlockKind::ListOrdered => Some(ListBlockRuleKind::Ordered),
            BlockKind::ListItem => Some(ListBlockRuleKind::Item),
            _ => None,
        }
    }

    pub(crate) fn unquoted_list_kind(&self) -> Option<UnquotedListKind> {
        match self.list_rule_kind()? {
            ListBlockRuleKind::Unordered => Some(UnquotedListKind::Ul),
            ListBlockRuleKind::Ordered => Some(UnquotedListKind::Ol),
            ListBlockRuleKind::Item => None,
        }
    }

    pub(crate) fn is_list_rule(&self) -> bool {
        self.list_rule_kind().is_some()
    }

    pub(crate) fn is_list_container(&self) -> bool {
        matches!(
            self.list_rule_kind(),
            Some(ListBlockRuleKind::Unordered | ListBlockRuleKind::Ordered)
        )
    }

    pub(crate) fn is_list_item(&self) -> bool {
        self.list_rule_kind() == Some(ListBlockRuleKind::Item)
    }

    pub(crate) fn accepts_star(&self) -> bool {
        self.accepts_star
    }

    pub(crate) fn accepts_score(&self) -> bool {
        self.accepts_score
    }

    #[cold]
    pub fn rule(&self) -> Rule {
        fn try_consume_fn<'r, 't>(
            _: &mut Parser<'r, 't>,
        ) -> ParseResult<'r, 't, Elements<'t>> {
            panic!("Pseudo rule for this block should not be executed directly!");
        }

        Rule {
            name: self.name,
            position: LineRequirement::Any,
            try_consume_fn,
        }
    }
}

impl Debug for BlockRule {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("BlockRule")
            .field("name", &self.name)
            .field("accepts_names", &self.accepts_names)
            .field("accepts_star", &self.accepts_star)
            .field("accepts_score", &self.accepts_score)
            .field(
                "accepts_newlines_outside_body",
                &self.accepts_newlines_outside_body,
            )
            .field("parse_fn", &(self.parse_fn as *const ()))
            .finish()
    }
}

pub type BlockParseFn = for<'r, 't, 'n> fn(
    &mut Parser<'r, 't>,
    &'n str,
    usize,
    bool,
    bool,
    bool,
) -> ParseResult<'r, 't, Elements<'t>>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn block_rule_metadata_helpers_cover_debug_and_rule() {
        let rule = blocks::BLOCK_DIV.rule();
        assert_eq!(rule.name(), "block-div");

        let debug = format!("{:?}", blocks::BLOCK_DIV);
        assert!(debug.contains("BlockRule"));
        assert!(debug.contains("block-div"));
        assert!(debug.contains("accepts_names"));
        assert!(debug.contains("accepts_star"));
        assert!(debug.contains("accepts_score"));
        assert!(debug.contains("accepts_newlines_outside_body"));
        assert!(debug.contains("parse_fn"));
    }

    #[test]
    #[should_panic(
        expected = "Pseudo rule for this block should not be executed directly"
    )]
    fn block_rule_pseudo_rule_panics_when_executed() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tokenization = crate::tokenize("[[div]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);

        let _ = blocks::BLOCK_DIV.rule().try_consume(&mut parser);
    }

    #[test]
    fn block_rule_list_kind_helpers_classify_list_and_non_list_rules() {
        assert_eq!(
            blocks::BLOCK_UL.list_rule_kind(),
            Some(ListBlockRuleKind::Unordered),
        );
        assert_eq!(
            blocks::BLOCK_UL.unquoted_list_kind(),
            Some(UnquotedListKind::Ul),
        );
        assert!(blocks::BLOCK_UL.is_list_rule());
        assert!(blocks::BLOCK_UL.is_list_container());
        assert!(!blocks::BLOCK_UL.is_list_item());

        assert_eq!(
            blocks::BLOCK_OL.list_rule_kind(),
            Some(ListBlockRuleKind::Ordered),
        );
        assert_eq!(
            blocks::BLOCK_OL.unquoted_list_kind(),
            Some(UnquotedListKind::Ol),
        );
        assert!(blocks::BLOCK_OL.is_list_rule());
        assert!(blocks::BLOCK_OL.is_list_container());
        assert!(!blocks::BLOCK_OL.is_list_item());

        assert_eq!(
            blocks::BLOCK_LI.list_rule_kind(),
            Some(ListBlockRuleKind::Item),
        );
        assert_eq!(blocks::BLOCK_LI.unquoted_list_kind(), None);
        assert!(blocks::BLOCK_LI.is_list_rule());
        assert!(!blocks::BLOCK_LI.is_list_container());
        assert!(blocks::BLOCK_LI.is_list_item());

        assert_eq!(blocks::BLOCK_DIV.list_rule_kind(), None);
        assert_eq!(blocks::BLOCK_DIV.unquoted_list_kind(), None);
        assert!(!blocks::BLOCK_DIV.is_list_rule());
        assert!(!blocks::BLOCK_DIV.is_list_container());
        assert!(!blocks::BLOCK_DIV.is_list_item());
    }
}
