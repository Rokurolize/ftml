/*
 * parsing/rule/bibliography_order.rs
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

//! Live Wikidot's ordered Text_Wiki rule list, as it applies to a bibliography body.
//!
//! Live Wikidot does not build a tree. It runs one ordered rewrite rule list over
//! the whole source and only then hands the flat markup to libtidy. `Bibliography`
//! is position 23: it claims the first range, turns `: label : text` lines into
//! bibitem tokens, and replaces every newline in the body with a space. The whole
//! bibliography is one line from then on.
//!
//! A construct written inside that body is therefore visible in the joined body
//! exactly when its rule ran before position 23, or when it runs after 23 with a
//! pattern that needs neither a line start nor a newline. The joined body has no
//! line starts and no newlines, so line-anchored rules never form.
//!
//! The tables below are the classification the model requires. The parser uses
//! them instead of hand-maintained ban lists; new lines through this module keep
//! the parser's bibliography behavior derived from the rule order alone.

use crate::parsing::rule::impls::block::BlockKind;

/// Where a Text_Wiki rule sits relative to `Bibliography` (position 23), and
/// what that means for text it would claim *inside* a bibliography body.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(crate) enum BibliographyBodyFormation {
    BeforeJoin,
    AfterJoinUnanchored,
    AfterJoinAnchored,
}

impl BibliographyBodyFormation {
    #[inline]
    pub(crate) fn forms_in_body(self) -> bool {
        matches!(
            self,
            BibliographyBodyFormation::BeforeJoin
                | BibliographyBodyFormation::AfterJoinUnanchored
        )
    }
}

use self::BibliographyBodyFormation::{
    AfterJoinAnchored, AfterJoinUnanchored, BeforeJoin,
};

/// The ordered Text_Wiki rule list live Wikidot runs (fossil `Text/Wiki.php`
/// `$rules`; `Ullist` is live's addition after `List`).
///
/// `AfterJoinAnchored` is used for rules whose pattern needs a line start or a
/// newline; `AfterJoinUnanchored` only when neither is required anywhere in the
/// matched text. The last three entries are the text passes, not constructs.
const WIKIDOT_RULES: &[(&str, BibliographyBodyFormation)] = &[
    ("include", BeforeJoin),
    ("prefilter", BeforeJoin),
    ("delimiter", BeforeJoin),
    ("code", BeforeJoin),
    ("form", BeforeJoin),
    ("raw", BeforeJoin),
    ("rawold", BeforeJoin),
    ("modulepre", BeforeJoin),
    ("module", BeforeJoin),
    ("module654", BeforeJoin),
    ("iftags", BeforeJoin),
    ("comment", BeforeJoin),
    ("iframe", BeforeJoin),
    ("date", BeforeJoin),
    ("math", BeforeJoin),
    ("concatlines", BeforeJoin),
    ("freelink", BeforeJoin),
    ("equationreference", BeforeJoin),
    ("footnote", BeforeJoin),
    ("footnoteitem", BeforeJoin),
    ("footnoteblock", BeforeJoin),
    ("bibitem", BeforeJoin),
    ("bibliography", BeforeJoin),
    ("bibcite", AfterJoinUnanchored),
    ("divprefilter", AfterJoinUnanchored),
    ("anchor", AfterJoinUnanchored),
    ("user", AfterJoinUnanchored),
    ("blockquote", AfterJoinAnchored),
    ("heading", AfterJoinAnchored),
    ("toc", AfterJoinAnchored),
    ("horiz", AfterJoinAnchored),
    ("separator", AfterJoinAnchored),
    ("clearfloat", AfterJoinAnchored),
    ("break", AfterJoinUnanchored),
    ("ahref", AfterJoinUnanchored),
    ("span", AfterJoinUnanchored),
    ("size", AfterJoinUnanchored),
    ("div", AfterJoinAnchored),
    ("divalign", AfterJoinAnchored),
    ("collapsible", AfterJoinUnanchored),
    ("tabview", AfterJoinAnchored),
    ("note", AfterJoinAnchored),
    ("gallery", AfterJoinAnchored),
    ("list", AfterJoinAnchored),
    ("ullist", AfterJoinUnanchored),
    ("deflist", AfterJoinAnchored),
    ("table", AfterJoinAnchored),
    ("tableadv", AfterJoinUnanchored),
    ("button", AfterJoinUnanchored),
    ("image", AfterJoinUnanchored),
    ("embed", AfterJoinUnanchored),
    ("social", AfterJoinUnanchored),
    ("file", AfterJoinUnanchored),
    ("center", AfterJoinAnchored),
    ("newline", BeforeJoin),
    ("paragraph", BeforeJoin),
    ("url", AfterJoinUnanchored),
    ("email", AfterJoinUnanchored),
    ("mathinline", AfterJoinUnanchored),
    ("interwiki", AfterJoinUnanchored),
    ("colortext", AfterJoinUnanchored),
    ("strong", AfterJoinUnanchored),
    ("emphasis", AfterJoinUnanchored),
    ("underline", AfterJoinUnanchored),
    ("strikethrough", AfterJoinUnanchored),
    ("tt", AfterJoinUnanchored),
    ("superscript", AfterJoinUnanchored),
    ("subscript", AfterJoinUnanchored),
    ("typography", AfterJoinUnanchored),
    ("tighten", BeforeJoin),
];

#[inline]
fn formation_for_live_rule(live_name: &str) -> Option<BibliographyBodyFormation> {
    WIKIDOT_RULES
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(live_name))
        .map(|&(_, formation)| formation)
}

/// Whether the live rule with that name can form inside a joined bibliography body.
///
/// Unknown names are not classified: callers keep their existing behavior.
pub(crate) fn live_rule_forms_in_bibliography_body(live_name: &str) -> Option<bool> {
    formation_for_live_rule(live_name).map(BibliographyBodyFormation::forms_in_body)
}

/// Whether a live rule with that name can never form inside a joined body.
#[inline]
pub(crate) fn live_rule_cannot_form_in_bibliography_body(live_name: &str) -> bool {
    live_rule_forms_in_bibliography_body(live_name) == Some(false)
}

/// Live rule name for a block parser rule, when the block is part of the
/// Text_Wiki order. `None` means the construct has no live rule (Wikijump-native
/// or save-time syntax), so the caller keeps its existing behavior.
fn live_name_for_block_rule(block_kind: BlockKind) -> Option<&'static str> {
    Some(match block_kind {
        BlockKind::Code => "code",
        BlockKind::Math => "math",
        BlockKind::Module => "module",
        BlockKind::IfTags => "iftags",
        BlockKind::Iframe => "iframe",
        BlockKind::Date => "date",
        BlockKind::Footnote => "footnote",
        BlockKind::FootnoteBlock => "footnoteblock",
        BlockKind::Bibcite => "bibcite",
        BlockKind::Anchor => "anchor",
        BlockKind::User => "user",
        BlockKind::Blockquote => "blockquote",
        BlockKind::TableOfContents => "toc",
        BlockKind::Div => "div",
        BlockKind::AlignCenter
        | BlockKind::AlignRight
        | BlockKind::AlignLeft
        | BlockKind::AlignJustify => "divalign",
        BlockKind::Collapsible => "collapsible",
        BlockKind::TabView => "tabview",
        BlockKind::Note => "note",
        BlockKind::Gallery => "gallery",
        BlockKind::ListUnordered | BlockKind::ListOrdered | BlockKind::ListItem => {
            "ullist"
        }
        BlockKind::Table => "tableadv",
        BlockKind::Button => "button",
        BlockKind::Embed | BlockKind::EmbedAudio | BlockKind::EmbedVideo => "embed",
        BlockKind::Social => "social",
        BlockKind::File => "file",
        BlockKind::Raw => "raw",
        BlockKind::Html => return None,
        _ => return None,
    })
}

/// Whether the block parser must refuse `block_kind` while inside a Wikidot
/// bibliography body because live's rule for it is line-anchored (or needs a
/// newline) and the joined body has neither.
pub(crate) fn block_rule_cannot_form_in_bibliography_body(block_kind: BlockKind) -> bool {
    live_name_for_block_rule(block_kind)
        .is_some_and(live_rule_cannot_form_in_bibliography_body)
}

/// Live rule name for a non-block parser rule, when that rule is part of the
/// Text_Wiki order.
fn live_name_for_line_rule(rule_name: &str) -> Option<&'static str> {
    Some(match rule_name {
        "center" => "center",
        "header" => "heading",
        "blockquote" => "blockquote",
        "table" => "table",
        "horizontal-rule" => "horiz",
        "clear-float" => "clearfloat",
        "list" => "list",
        _ => return None,
    })
}

/// Whether the parser must skip `rule_name` while inside a Wikidot bibliography
/// body because live's rule for it is line-anchored and the joined body has no
/// line starts.
pub(crate) fn line_rule_cannot_form_in_bibliography_body(rule_name: &str) -> bool {
    live_name_for_line_rule(rule_name)
        .is_some_and(live_rule_cannot_form_in_bibliography_body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bibliography_position_is_the_rule_list_position() {
        let position = WIKIDOT_RULES
            .iter()
            .position(|(name, _)| *name == "bibliography")
            .expect("bibliography is in the live rule list");
        assert_eq!(position, 22, "live position 23, zero-based");
        assert_eq!(
            WIKIDOT_RULES[position].1,
            BibliographyBodyFormation::BeforeJoin,
        );
    }

    #[test]
    fn rule_order_classifies_constructs_against_bibliography_23() {
        for name in [
            "code",
            "math",
            "module",
            "iftags",
            "comment",
            "iframe",
            "date",
            "footnote",
            "footnoteblock",
            "bibitem",
        ] {
            assert_eq!(
                live_rule_forms_in_bibliography_body(name),
                Some(true),
                "{name} ran before Bibliography (23)",
            );
        }

        for name in ["bibcite", "span", "size", "collapsible", "ahref", "ullist"] {
            assert_eq!(
                live_rule_forms_in_bibliography_body(name),
                Some(true),
                "{name} runs after 23 without needing a line start or newline",
            );
        }

        for name in [
            "list",
            "deflist",
            "table",
            "blockquote",
            "heading",
            "divalign",
            "tabview",
            "center",
            "horiz",
            "clearfloat",
            "div",
        ] {
            assert_eq!(
                live_rule_forms_in_bibliography_body(name),
                Some(false),
                "{name} is line-anchored and never forms in the joined body",
            );
        }

        assert_eq!(live_rule_forms_in_bibliography_body("unknown-rule"), None);
        assert!(block_rule_cannot_form_in_bibliography_body(BlockKind::Div));
        assert!(block_rule_cannot_form_in_bibliography_body(
            BlockKind::TabView
        ));
        assert!(!block_rule_cannot_form_in_bibliography_body(
            BlockKind::Code
        ));
        assert!(!block_rule_cannot_form_in_bibliography_body(
            BlockKind::Table
        ));
        assert!(!block_rule_cannot_form_in_bibliography_body(
            BlockKind::Html
        ));
        assert!(!block_rule_cannot_form_in_bibliography_body(
            BlockKind::Paragraph
        ));
        assert!(line_rule_cannot_form_in_bibliography_body("list"));
        assert!(line_rule_cannot_form_in_bibliography_body("header"));
        assert!(!line_rule_cannot_form_in_bibliography_body("bibcite"));
    }
}

#[cfg(test)]
mod targeted_bibliography_order_tests {
    use super::*;

    #[test]
    fn block_kind_rule_names_cover_bibcite_anchor_embed_and_social() {
        for kind in [
            BlockKind::Bibcite,
            BlockKind::Anchor,
            BlockKind::User,
            BlockKind::Blockquote,
            BlockKind::Social,
            BlockKind::Embed,
            BlockKind::EmbedAudio,
            BlockKind::EmbedVideo,
            BlockKind::File,
            BlockKind::Raw,
        ] {
            let _ = live_name_for_block_rule(kind);
            let _ = block_rule_cannot_form_in_bibliography_body(kind);
        }
    }
}
