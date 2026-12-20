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
    let html = render_wikidot(
        "> [[ul_]]\n> x\n> : K : V\n> [[li]]fin[[/li]]\n> [[/ul]]\n> \n> @@ @@next",
    );
    assert_eq!(
        html.trim_end(),
        "<blockquote><ul>\n<li style=\"list-style: none\">x<br />\n<dl>\n<dt>K</dt>\n<dd>V<ul>\n<li>fin</li>\n</ul></dd>\n</dl>\n\n<p><span style=\"white-space: pre-wrap;\">&#32;</span>next</p></blockquote>",
    );
}

#[test]
fn cap3193_tail694_strike_tail_stays_unabsorbed() {
    let html = render_wikidot("[[ul_]]\nx\n: K : V\n[[li]]fin[[/li]]\n[[/ul]]--a--");
    assert_eq!(
        html.trim_end(),
        "<ul>\n<li style=\"list-style: none\">x<br />\n<dl>\n<dt>K</dt>\n<dd>V<ul>\n<li>fin</li>\n</ul></dd>\n</dl>\n\n<span style=\"text-decoration: line-through;\">a</span>",
    );
}

#[test]
fn cap3193_tail697_tail_without_deflist_value_stays_unabsorbed() {
    let html = render_wikidot(
        "> [[ol]]\n[[li]]u[[/li]]\n[[ol_]]\nx\n: K : V\n[[li]]fin[[/li]]\n[[/ol]][[/ol]]next",
    );
    assert_eq!(
        html.trim_end(),
        "<ul>\n<li>u\n<ol>\n<li style=\"list-style: none\">x<br />\n<dl>\n<dt>K</dt>\n<dd>V<ul>\n<li>fin</li>\n</ul></dd>\n</dl>\n</li>\n</ol>\n\n\nnext",
    );
}

#[test]
fn cap3193_tail2788_literal_div_lead_becomes_text() {
    let html = render_wikidot("[[div]][[ul]][[/div]]\n\n[[ul]][[/ul]]");
    assert_eq!(
        html.trim_end(),
        "[[div]]<ul>\n<li style=\"list-style: none\">[[/div]][[ul]]</li>\n</ul><br />",
    );
}

#[test]
fn cap3193_tail382_quote_arms_newlines_and_renders_terminated() {
    let html = render_wikidot(
        "[[ul]][[li style=\"list-style: none\"]]x\n> q _\n: K : V\n[[/li]][[/ul]]",
    );
    assert_eq!(
        html.trim_end(),
        "<ul>\n<li style=\"list-style: none\">x\n<blockquote>\nq<br />\n<br />\n</blockquote>\n<dl>\n<dt>K</dt>\n<dd>V</dd>\n</dl>\n</li>\n</ul>",
    );
}
