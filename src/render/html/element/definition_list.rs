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
use crate::tree::{ContainerType, DefinitionListItem};

const WIKIDOT_TERM_TRIM: [char; 6] = [' ', '\t', '\n', '\r', '\0', '\u{000b}'];

fn wikidot_term_element_renders_empty(element: &Element) -> bool {
    match element {
        Element::Text(text) => text.trim_matches(WIKIDOT_TERM_TRIM).is_empty(),
        Element::Container(container)
            if matches!(
                container.ctype(),
                ContainerType::Span
                    | ContainerType::Size
                    | ContainerType::Bold
                    | ContainerType::Italics
                    | ContainerType::Underline
                    | ContainerType::Strikethrough
                    | ContainerType::Superscript
                    | ContainerType::Subscript
            ) && !container.attributes().get().contains_key("id") =>
        {
            wikidot_term_renders_empty(container.elements())
        }
        _ => false,
    }
}

fn wikidot_term_source_has_raw_pair(key_string: &str) -> bool {
    // Only the space and tab separators are live-backed (REFCORR351
    // q01); other whitespace between the raws keeps the omission
    // pinned by test/definition-list/empty-raw-whitespace-term.
    key_string
        .split([' ', '\t'])
        .filter(|token| matches!(*token, "@@@@" | "@<>@"))
        .count()
        >= 2
}

fn wikidot_term_renders_empty(elements: &[Element]) -> bool {
    elements.iter().all(wikidot_term_element_renders_empty)
}

fn wikidot_term_has_block_element(elements: &[Element]) -> bool {
    elements.iter().any(|element| match element {
        Element::Image(image) if image.alignment.is_some() => true,
        Element::Table(_)
        | Element::List { .. }
        | Element::DefinitionList(_)
        | Element::Code(_)
        | Element::HorizontalRule => true,
        Element::Container(container) => {
            matches!(
                container.ctype(),
                ContainerType::Div
                    | ContainerType::Blockquote
                    | ContainerType::Paragraph
                    | ContainerType::Align(_)
                    | ContainerType::Header(_)
            ) || wikidot_term_has_block_element(container.elements())
        }
        _ => false,
    })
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
        } in items
        {
            let render_term = if ctx.layout().legacy() {
                // REFCORR351 q01: a term whose source held a raw pair
                // renders empty but still allocates its <dt></dt> on
                // live Wikidot. A single empty inline (an empty span)
                // allocates nothing and the tag is omitted, as pinned
                // by wikidot_definition_list_omits_empty_inline_markup_terms.
                !wikidot_term_renders_empty(key_elements)
                    || wikidot_term_source_has_raw_pair(key_string)
            } else {
                !key_elements.is_empty()
            };
            if render_term {
                if ctx.layout().legacy() && wikidot_term_has_block_element(key_elements) {
                    ctx.html().dd().contents(key_elements);
                } else {
                    ctx.html().dt().contents(key_elements);
                }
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
fn wikidot_definition_list_keeps_dt_for_placeholder_only_term() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    for source in [": @@@@ @@@@ : v", ": @@@@\t@@@@ : v"] {
        let tokenization = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{errors:#?}");
        assert_eq!(
            HtmlRender.render(&tree, &page_info, &settings).body,
            "<dl>\n<dt></dt>\n<dd>v</dd>\n</dl>\n",
            "source {source:?}",
        );
    }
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

#[test]
fn wikidot_definition_list_omits_empty_inline_markup_terms() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    let render = |source: &str| {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    for source in [
        ": [[span]][[/span]] : def",
        ": [[span class=\"x\"]][[/span]] : def",
        ": **** : def",
        ": //// : def",
        ": [[size 120%]][[/size]] : def",
        ": [!-- c --] : def",
        ": @@@@ : def",
        // The raw-pair source ": @@@@ @@@@ : def" used to sit in this
        // list, but the REFCORR351 q01 live capture shows it allocating
        // an empty <dt></dt>; it is pinned by
        // wikidot_definition_list_keeps_dt_for_placeholder_only_term.
    ] {
        assert_eq!(render(source), "<dl>\n<dd>def</dd>\n</dl>\n", "{source}");
    }

    assert_eq!(
        render(": [[span id=\"a\"]][[/span]] : def"),
        "<dl>\n<dt><span id=\"u-a\"></span></dt>\n<dd>def</dd>\n</dl>\n",
    );
    assert_eq!(
        render(": [[# foo]] : def"),
        "<dl>\n<dt><a name=\"foo\"></a></dt>\n<dd>def</dd>\n</dl>\n",
    );
    assert_eq!(
        render(": @@ @@ : def"),
        "<dl>\n<dt><span style=\"white-space: pre-wrap;\">&#32;</span></dt>\n<dd>def</dd>\n</dl>\n",
    );
}

#[test]
fn wikidot_definition_list_repairs_block_terms_to_dd() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    let render = |source: &str| {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    assert_eq!(
        render(": [[table]][[row]][[cell]]a[[/cell]][[/row]][[/table]] : def"),
        "<dl>\n<dd><table>\n<tr>\n<td>a</td>\n</tr>\n</table></dd>\n<dd>def</dd>\n</dl>\n",
    );
    assert_eq!(
        render(": [[f<image http://example.com/a.png]] : def"),
        "<dl>\n<dd><div class=\"image-container floatleft\"><img src=\"http://example.com/a.png\" alt=\"a.png\" class=\"image\"></div></dd>\n<dd>def</dd>\n</dl>\n",
    );
    assert_eq!(
        render(": [[=image http://example.com/a.png]] : def"),
        "<dl>\n<dd><div class=\"image-container aligncenter\"><img src=\"http://example.com/a.png\" alt=\"a.png\" class=\"image\"></div></dd>\n<dd>def</dd>\n</dl>\n",
    );
    assert_eq!(
        render(": [[image http://example.com/a.png]] : def"),
        "<dl>\n<dt><img src=\"http://example.com/a.png\" alt=\"a.png\" class=\"image\"></dt>\n<dd>def</dd>\n</dl>\n",
    );
}
