/*
 * test/cap3193_tails.rs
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
use crate::tree::{ContainerType, Element, ListItem, SyntaxTree};

fn check_wikidot<R>(source: &str, check: impl FnOnce(&SyntaxTree<'_>) -> R) -> R {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = crate::tokenize(source);
    let result = crate::parse(&tokenization, &page_info, &settings);
    let (tree, _errors) = result.into();
    check(&tree)
}

fn render_wikidot(source: &str) -> String {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = crate::tokenize(source);
    let result = crate::parse(&tokenization, &page_info, &settings);
    let (tree, _errors) = result.into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn cap3193_tail677_multi_element_paragraph_tail_stays_unabsorbed() {
    check_wikidot(
        "> [[ul_]]\n> x\n> : K : V\n> [[li]]fin[[/li]]\n> [[/ul]]\n> \n> @@ @@next",
        |tree| {
            let [Element::Container(quote)] = tree.elements.as_slice() else {
                panic!(
                    "expected one blockquote, got {:?}",
                    tree.elements.as_slice()
                );
            };
            assert_eq!(quote.ctype(), ContainerType::Blockquote);
            let [Element::List { items, .. }, Element::Container(paragraph)] =
                quote.elements()
            else {
                panic!("expected list then paragraph, got {:?}", quote.elements());
            };
            assert_eq!(paragraph.ctype(), ContainerType::Paragraph);
            let [Element::Raw(_), Element::Text(tail)] = paragraph.elements() else {
                panic!(
                    "expected raw then text tail, got {:?}",
                    paragraph.elements()
                );
            };
            assert_eq!(tail, "next");
            let [ListItem::Elements { elements, .. }] = items.as_slice() else {
                panic!("expected one elements item, got {items:?}");
            };
            let [
                Element::Text(_),
                Element::LineBreak,
                Element::DefinitionList(deflist),
            ] = elements.as_slice()
            else {
                panic!("expected text, break, deflist, got {elements:?}");
            };
            let [item] = deflist.as_slice() else {
                panic!("expected one deflist item, got {deflist:?}");
            };
            let [Element::Text(value), Element::List { .. }] =
                item.value_elements.as_slice()
            else {
                panic!(
                    "expected text then list value, got {:?}",
                    item.value_elements
                );
            };
            assert_eq!(value, "V");
        },
    );
}

#[test]
fn cap3193_tail694_strike_tail_stays_unabsorbed() {
    check_wikidot(
        "[[ul_]]\nx\n: K : V\n[[li]]fin[[/li]]\n[[/ul]]--a--",
        |tree| {
            let [Element::List { .. }, Element::Container(strike)] =
                tree.elements.as_slice()
            else {
                panic!(
                    "expected list then strike, got {:?}",
                    tree.elements.as_slice()
                );
            };
            assert_eq!(strike.ctype(), ContainerType::Strikethrough);
            let [Element::Text(text)] = strike.elements() else {
                panic!("expected one text element, got {:?}", strike.elements());
            };
            assert_eq!(text, "a");
        },
    );
}

#[test]
fn cap3193_tail697_tail_without_deflist_value_stays_unabsorbed() {
    check_wikidot(
        "> [[ol]]\n[[li]]u[[/li]]\n[[ol_]]\nx\n: K : V\n[[li]]fin[[/li]]\n[[/ol]][[/ol]]next",
        |tree| {
            let [Element::List { .. }, Element::Text(tail)] = tree.elements.as_slice()
            else {
                panic!(
                    "expected list then text, got {:?}",
                    tree.elements.as_slice()
                );
            };
            assert_eq!(tail, "next");
        },
    );
}

#[test]
fn cap3193_tail2788_literal_div_lead_becomes_text() {
    check_wikidot("[[div]][[ul]][[/div]]\n\n[[ul]][[/ul]]", |tree| {
        let [
            Element::Text(lead),
            Element::List { .. },
            Element::LineBreak,
        ] = tree.elements.as_slice()
        else {
            panic!(
                "expected text, list, break, got {:?}",
                tree.elements.as_slice()
            );
        };
        assert_eq!(lead, "[[div]]");
    });
}

#[test]
fn cap3193_tail382_quote_arms_newlines_and_renders_terminated() {
    let source =
        "[[ul]][[li style=\"list-style: none\"]]x\n> q _\n: K : V\n[[/li]][[/ul]]";
    check_wikidot(source, |tree| {
        let [Element::List { items, .. }] = tree.elements.as_slice() else {
            panic!("expected one list, got {:?}", tree.elements.as_slice());
        };
        let [ListItem::Elements { elements, .. }] = items.as_slice() else {
            panic!("expected one elements item, got {items:?}");
        };
        let quote = elements
            .iter()
            .find_map(|element| match element {
                Element::Container(container)
                    if container.ctype() == ContainerType::Blockquote =>
                {
                    Some(container)
                }
                _ => None,
            })
            .expect("expected a blockquote in the item");
        assert!(quote.has_internal_flag(
            crate::tree::WikidotInternalFlags::BLOCKQUOTE_BLOCK_NEWLINES
        ));
        let [Element::Text(text), Element::LineBreak, Element::LineBreak] =
            quote.elements()
        else {
            panic!("expected text then two breaks, got {:?}", quote.elements());
        };
        assert_eq!(text, "q");
    });
    let html = render_wikidot(source);
    assert_eq!(
        html.trim_end(),
        "<ul>\n<li style=\"list-style: none\">x\n<blockquote>\nq<br />\n<br />\n</blockquote>\n<dl>\n<dt>K</dt>\n<dd>V</dd>\n</dl>\n</li>\n</ul>",
    );
}
