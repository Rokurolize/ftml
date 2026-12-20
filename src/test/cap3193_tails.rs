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
            let mut verified = 0;
            assert_eq!(tree.elements.len(), 1);
            if let Element::Container(quote) = &tree.elements[0] {
                assert_eq!(quote.ctype(), ContainerType::Blockquote);
                assert_eq!(quote.elements().len(), 2);
                if let Element::Container(paragraph) = &quote.elements()[1] {
                    assert_eq!(paragraph.ctype(), ContainerType::Paragraph);
                    assert_eq!(paragraph.elements().len(), 2);
                    assert!(matches!(paragraph.elements()[0], Element::Raw(_)));
                    if let Element::Text(tail) = &paragraph.elements()[1] {
                        assert_eq!(tail, "next");
                        verified += 1;
                    }
                }
                if let Element::List { items, .. } = &quote.elements()[0] {
                    assert_eq!(items.len(), 1);
                    if let ListItem::Elements { elements, .. } = &items[0] {
                        assert_eq!(elements.len(), 3);
                        if let Element::DefinitionList(deflist) = &elements[2] {
                            if let [item] = deflist.as_slice() {
                                if let [Element::Text(value), Element::List { .. }] =
                                    item.value_elements.as_slice()
                                {
                                    assert_eq!(value, "V");
                                    verified += 1;
                                }
                            }
                        }
                    }
                }
            }
            assert_eq!(verified, 2);
        },
    );
}

#[test]
fn cap3193_tail694_strike_tail_stays_unabsorbed() {
    check_wikidot(
        "[[ul_]]\nx\n: K : V\n[[li]]fin[[/li]]\n[[/ul]]--a--",
        |tree| {
            let mut verified = 0;
            if let [Element::List { .. }, Element::Container(strike)] =
                tree.elements.as_slice()
            {
                assert_eq!(strike.ctype(), ContainerType::Strikethrough);
                if let [Element::Text(text)] = strike.elements() {
                    assert_eq!(text, "a");
                    verified += 1;
                }
            }
            assert_eq!(verified, 1);
        },
    );
}

#[test]
fn cap3193_tail697_tail_without_deflist_value_stays_unabsorbed() {
    check_wikidot(
        "> [[ol]]\n[[li]]u[[/li]]\n[[ol_]]\nx\n: K : V\n[[li]]fin[[/li]]\n[[/ol]][[/ol]]next",
        |tree| {
            let mut verified = 0;
            assert_eq!(tree.elements.len(), 2);
            assert!(matches!(tree.elements[0], Element::List { .. }));
            if let Element::Text(tail) = &tree.elements[1] {
                assert_eq!(tail, "next");
                verified += 1;
            }
            assert_eq!(verified, 1);
        },
    );
}

#[test]
fn cap3193_tail2788_literal_div_lead_becomes_text() {
    check_wikidot("[[div]][[ul]][[/div]]\n\n[[ul]][[/ul]]", |tree| {
        let mut verified = 0;
        assert_eq!(tree.elements.len(), 3);
        if let Element::Text(lead) = &tree.elements[0] {
            assert_eq!(lead, "[[div]]");
            verified += 1;
        }
        assert!(matches!(tree.elements[1], Element::List { .. }));
        assert!(matches!(tree.elements[2], Element::LineBreak));
        assert_eq!(verified, 1);
    });
}

#[test]
fn cap3193_tail382_quote_arms_newlines_and_renders_terminated() {
    let source =
        "[[ul]][[li style=\"list-style: none\"]]x\n> q _\n: K : V\n[[/li]][[/ul]]";
    check_wikidot(source, |tree| {
        let mut verified = 0;
        if let [Element::List { items, .. }] = tree.elements.as_slice() {
            if let [ListItem::Elements { elements, .. }] = items.as_slice() {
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
                if let [Element::Text(text), Element::LineBreak, Element::LineBreak] =
                    quote.elements()
                {
                    assert_eq!(text, "q");
                    verified += 1;
                }
            }
        }
        assert_eq!(verified, 1);
    });
    let html = render_wikidot(source);
    assert_eq!(
        html.trim_end(),
        "<ul>\n<li style=\"list-style: none\">x\n<blockquote>\nq<br />\n<br />\n</blockquote>\n<dl>\n<dt>K</dt>\n<dd>V</dd>\n</dl>\n</li>\n</ul>",
    );
}
