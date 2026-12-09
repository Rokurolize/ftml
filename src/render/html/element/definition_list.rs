/*
 * render/html/element/definition_list.rs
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
use crate::tree::DefinitionListItem;

const WIKIDOT_TERM_TRIM: [char; 6] = [' ', '\t', '\n', '\r', '\0', '\u{000b}'];

fn wikidot_term_source_projection(term: &str) -> (bool, bool) {
    let mut stripped = String::with_capacity(term.len());
    let mut rest = term;
    loop {
        let comment = rest.find("[!--");
        let raw = rest.find("@@@@");
        let discard = rest
            .char_indices()
            .find(|(_, character)| crate::parsing::is_discarded_control(*character))
            .map(|(index, _)| index);
        let next = match (comment, raw, discard) {
            (None, None, None) => {
                stripped.push_str(rest);
                break;
            }
            (comment, raw, discard) => [comment, raw, discard]
                .into_iter()
                .flatten()
                .min()
                .expect("one candidate is present"),
        };
        stripped.push_str(&rest[..next]);
        rest = &rest[next..];
        if rest.starts_with("[!--") {
            let after = &rest[4..];
            let Some(end) = after.find("--]") else {
                stripped.push_str(rest);
                break;
            };
            rest = &after[end + 3..];
            continue;
        }
        if rest.starts_with("@@@@") {
            rest = &rest[4..];
            continue;
        }
        let character = rest
            .chars()
            .next()
            .expect("nonempty pending discarded control");
        rest = &rest[character.len_utf8()..];
    }
    let visible = !stripped.is_empty();
    let padding = stripped.trim_matches(WIKIDOT_TERM_TRIM).is_empty();
    (visible, padding)
}

pub fn render_definition_list(ctx: &mut HtmlContext, items: &[DefinitionListItem]) {
    debug!("Rendering definition list (length {})", items.len());

    ctx.html().dl().inner(|ctx| {
        if ctx.layout().legacy() {
            ctx.push_raw('\n');
        }
        for DefinitionListItem {
            key_string,
            key_elements,
            value_elements,
            ..
        } in items
        {
            let legacy_term = ctx
                .layout()
                .legacy()
                .then(|| wikidot_term_source_projection(key_string));
            let render_term = match legacy_term {
                Some((visible, _)) => visible,
                None => !key_elements.is_empty(),
            };
            if render_term {
                let contents: &[Element] = match legacy_term {
                    Some((_, true)) => &[],
                    _ => key_elements.as_slice(),
                };
                ctx.html().dt().contents(contents);
                if ctx.layout().legacy() {
                    ctx.push_raw('\n');
                }
            }
            ctx.html().dd().contents(value_elements);
            if ctx.layout().legacy() {
                ctx.push_raw('\n');
            }
        }
    });
    if ctx.layout().legacy() {
        ctx.push_raw('\n');
    }
}

#[test]
fn wikidot_definition_list_omits_an_empty_term_tag() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = crate::tokenize(":  : Value");
    let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        HtmlRender.render(&tree, &page_info, &settings).body,
        "<dl>\n<dd>Value</dd>\n</dl>\n",
    );
}

#[test]
fn wikidot_term_source_projection_matches_live_term_omission() {
    assert_eq!(wikidot_term_source_projection("@@@@"), (false, true));
    assert_eq!(wikidot_term_source_projection("@@@@ @@@@"), (true, true));
    assert_eq!(wikidot_term_source_projection("@@@@\t@@@@"), (true, true));
    assert_eq!(wikidot_term_source_projection("@@@@\0@@@@"), (false, true));
    assert_eq!(
        wikidot_term_source_projection("@@@@\u{000b}@@@@"),
        (false, true)
    );
    assert_eq!(
        wikidot_term_source_projection("@@@@\u{000c}@@@@"),
        (false, true)
    );
    assert_eq!(wikidot_term_source_projection("[!--x--]"), (false, true));
    assert_eq!(
        wikidot_term_source_projection("@@@@ [!--x--] @@@@"),
        (true, true)
    );
    assert_eq!(wikidot_term_source_projection("@@@@x@@@@"), (true, false));
}

#[test]
fn wikidot_definition_lists_keep_tag_separating_newlines() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = crate::tokenize(": Alpha : One\n: Beta : Two");
    let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
    assert!(errors.is_empty());

    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert_eq!(
        html,
        "<dl>\n<dt>Alpha</dt>\n<dd>One</dd>\n<dt>Beta</dt>\n<dd>Two</dd>\n</dl>\n",
    );
}

#[test]
fn wikidot_definition_list_value_ending_in_list_has_no_trailing_break() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = crate::tokenize(": term : [[ul]]a[[/ul]]");
    let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
    assert!(errors.is_empty());

    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert_eq!(
        html,
        "<dl>\n<dt>term</dt>\n<dd><ul>\n<li style=\"list-style: none\">a</li>\n</ul></dd>\n</dl>\n",
    );
}
