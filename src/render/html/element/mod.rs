/*
 * render/html/element/mod.rs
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

mod audio;
mod bibliography;
mod block_frame;
mod button;
mod clear_float;
mod collapsible;
mod container;
mod date;
mod definition_list;
mod embed;
mod embed_video;
mod file;
mod footnotes;
mod gallery;
mod iframe;
mod image;
mod include;
mod input;
mod link;
mod list;
mod math;
mod module;
mod social;
mod style;
mod table;
mod tabs;
pub(crate) mod text;
mod toc;
mod user;
mod video;

mod prelude {
    pub use super::super::attributes::AddedAttributes;
    pub use super::super::context::HtmlContext;
    pub use super::super::random::Random;
    pub use super::{render_element, render_elements};
    pub use crate::layout::Layout;
    pub use crate::tree::Element;
}

use self::audio::render_audio;
use self::bibliography::{
    WikidotBibliographyResidualCrossing, WikidotBibliographyTrailing, render_bibcite,
    render_bibliography, render_wikidot_bibliography,
    wikidot_bibliography_residual_crossing,
};
use self::block_frame::{BlockFrame, render_block_frame};
use self::button::render_standalone_button;
use self::clear_float::render_clear_float;
use self::collapsible::{Collapsible, render_collapsible, render_wikidot_frame_link};
use self::container::{render_color, render_container};
use self::date::render_date;
use self::definition_list::render_definition_list;
use self::embed::render_embed;
use self::embed_video::render_embed_video;
use self::file::render_file_link;
use self::footnotes::{render_footnote, render_footnote_block};
use self::gallery::render_gallery;
use self::iframe::{render_html, render_iframe};
use self::image::render_image;
use self::include::{render_include, render_variable};
use self::input::{render_checkbox, render_radio_button};
use self::link::{render_anchor, render_anchor_target, render_link};
use self::list::render_list;
pub(crate) use self::math::{
    preregister_wikidot_equations, render_equation_reference, render_math_block,
    render_math_inline, render_wikidot_equation_number,
};
use self::module::render_module;
use self::social::render_social_buttons;
use self::style::render_style;
use self::table::render_table;
pub(crate) use self::tabs::preregister_wikidot_tabview_navs;
use self::tabs::render_tabview;
use self::text::{
    CodeDisplay, render_code, render_email, render_email_described, render_form_line,
    render_wikitext_angle_raw, render_wikitext_raw,
};
use self::toc::render_table_of_contents;
use self::user::render_user;
use self::video::render_video;
use super::HtmlContext;
use super::attributes::AddedAttributes;
use crate::tree::{
    CodeBlock, ContainerType, Element, ListItem, PartialElement, WikidotBlockCloseKind,
};
use ref_map::*;

fn legacy_bare_text_block(element: &Element) -> bool {
    match element {
        Element::Table(_)
        | Element::List { .. }
        | Element::TabView(_)
        | Element::Collapsible { .. }
        | Element::Code(_) => true,
        Element::Container(container) => matches!(
            container.ctype(),
            ContainerType::Paragraph
                | ContainerType::Div
                | ContainerType::Blockquote
                | ContainerType::Note
                | ContainerType::Align(_)
                | ContainerType::Header(_)
        ),
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct PreviousElementSummary {
    exists: bool,
    bare_text_block: bool,
    paragraph: bool,
    collapsible: bool,
    line_break: bool,
    table: bool,
}

impl PreviousElementSummary {
    fn other() -> Self {
        Self {
            exists: true,
            ..Self::default()
        }
    }

    fn from_element(element: Option<&Element<'_>>) -> Self {
        let Some(element) = element else {
            return Self::default();
        };
        Self {
            exists: true,
            bare_text_block: legacy_bare_text_block(element),
            paragraph: matches!(
                element,
                Element::Container(container)
                    if container.ctype() == ContainerType::Paragraph
            ),
            collapsible: matches!(element, Element::Collapsible(_)),
            line_break: matches!(element, Element::LineBreak | Element::LineBreaks(_)),
            table: matches!(element, Element::Table(_)),
        }
    }
}

fn render_text_run(
    ctx: &mut HtmlContext,
    mut run: String,
    previous: PreviousElementSummary,
    next_is_table: bool,
    next_is_collapsible: bool,
    starts_with_newline: bool,
    run_has_content: bool,
) {
    let legacy = ctx.layout().legacy();
    let prev_is_block = legacy && previous.bare_text_block;
    let prev_is_paragraph = legacy && previous.paragraph;
    let prev_is_collapsible = legacy && previous.collapsible;
    let prev_is_break = legacy && previous.line_break;

    if prev_is_block && run_has_content && !starts_with_newline {
        ctx.push_raw('\n');
    }
    if next_is_collapsible {
        run.truncate(run.trim_end_matches([' ', '\t']).len());
    }
    if prev_is_block && starts_with_newline {
        let rest = run.strip_prefix('\n').expect("leading newline run");
        ctx.push_raw('\n');
        ctx.push_escaped_text(rest.trim_start_matches([' ', '\t']));
    } else if prev_is_paragraph || prev_is_collapsible || prev_is_break {
        ctx.push_escaped_text(run.trim_start_matches([' ', '\t']));
    } else {
        ctx.push_escaped_text(&run);
    }
    if !run.ends_with('\n')
        && ((next_is_table && run_has_content)
            || (next_is_collapsible
                && (!run.is_empty()
                    || (previous.exists && !prev_is_block && !prev_is_break))))
    {
        ctx.push_raw('\n');
    }
}

fn wikidot_needs_element_separator(
    element: &Element<'_>,
    next: Option<&Element<'_>>,
) -> bool {
    matches!(
        (element, next),
        (Element::HorizontalRule, Some(Element::HorizontalRule))
    ) || matches!(
        (element, next),
        (
            Element::Math(prev_math),
            Some(Element::Math(next_math)),
        ) if self::math::wikidot_math_number_will_render(
            prev_math.environment.as_deref(),
            &prev_math.latex_source,
        ) && self::math::wikidot_math_number_will_render(
            next_math.environment.as_deref(),
            &next_math.latex_source,
        )
    ) || matches!(
        (element, next),
        (Element::Container(prev), Some(Element::Container(next)))
            if prev.ctype() == ContainerType::Paragraph
                && next.ctype() == ContainerType::Div
                && next
                    .attributes()
                    .get()
                    .get("class")
                    .is_some_and(|class| class.as_ref() == "error-block")
    )
}

pub fn render_elements(ctx: &mut HtmlContext, elements: &[Element]) {
    debug!("Rendering elements (length {})", elements.len());

    let mut index = 0;
    while index < elements.len() {
        crate::work::record_work(1);
        match &elements[index] {
            Element::Text(_) => {
                let legacy = ctx.layout().legacy();
                let previous = PreviousElementSummary::from_element(
                    index
                        .checked_sub(1)
                        .and_then(|previous| elements.get(previous)),
                );
                let mut run_end = index;
                while matches!(elements.get(run_end + 1), Some(Element::Text(_))) {
                    run_end += 1;
                }
                let next_is_table = legacy
                    && matches!(elements.get(run_end + 1), Some(Element::Table(_)));
                let next_is_collapsible = legacy
                    && matches!(
                        elements.get(run_end + 1),
                        Some(Element::Collapsible { .. })
                    );
                let starts_with_newline = matches!(
                    &elements[index],
                    Element::Text(text) if text.starts_with('\n')
                );
                let run_has_content = elements[index..=run_end].iter().any(
                    |element| matches!(element, Element::Text(text) if !text.is_empty()),
                );
                let mut run = String::new();
                while index <= run_end {
                    let Element::Text(text) = &elements[index] else {
                        unreachable!();
                    };
                    run.push_str(text);
                    index += 1;
                }
                render_text_run(
                    ctx,
                    run,
                    previous,
                    next_is_table,
                    next_is_collapsible,
                    starts_with_newline,
                    run_has_content,
                );
            }
            Element::BibliographyBlock {
                index: bib_index,
                title,
                ..
            } if ctx.layout().legacy() => {
                if let Some(bibliography) = ctx.get_bibliography(*bib_index) {
                    let title = title.ref_map(|s| s.as_ref().as_ref());
                    let title_default = ctx
                        .handle()
                        .get_message(ctx.language(), "bibliography-block-title");
                    let title_ref: &str = title.map_or(title_default, |v| v);

                    let trailing =
                        match wikidot_bibliography_residual_crossing(bibliography) {
                            Some(WikidotBibliographyResidualCrossing::OuterTable) => {
                                elements.get(index + 1).and_then(|next| match next {
                                    Element::Container(container)
                                        if container.ctype()
                                            == ContainerType::Paragraph =>
                                    {
                                        Some(WikidotBibliographyTrailing::InsideBibitems(
                                            next,
                                        ))
                                    }
                                    _ => None,
                                })
                            }
                            Some(WikidotBibliographyResidualCrossing::OuterList) => {
                                elements.get(index + 1).and_then(|next| match next {
                                    Element::Container(container)
                                        if container.ctype()
                                            == ContainerType::Paragraph =>
                                    {
                                        Some(WikidotBibliographyTrailing::AfterBibitems(
                                            next,
                                        ))
                                    }
                                    _ => None,
                                })
                            }
                            None => None,
                        };

                    let title_arg = if title_ref
                        == crate::tree::WIKIDOT_EXPLICIT_EMPTY_LABEL_MARKER
                        || bibliography.wikidot_empty_title()
                    {
                        Some("")
                    } else if title_ref.is_empty() {
                        None
                    } else {
                        Some(title_ref)
                    };
                    render_wikidot_bibliography(ctx, title_arg, bibliography, trailing);
                    index += 1;
                    if trailing.is_some() {
                        index += 1;
                    }
                } else {
                    let element = &elements[index];
                    render_element(ctx, element);
                    index += 1;
                }
                continue;
            }
            element => {
                let prev_is_table = index
                    .checked_sub(1)
                    .and_then(|i| elements.get(i))
                    .is_some_and(|e| matches!(e, Element::Table(_)));
                ctx.set_wikidot_prev_sibling_is_table(prev_is_table);
                render_element(ctx, element);
                index += 1;
                if ctx.layout().legacy()
                    && wikidot_needs_element_separator(element, elements.get(index))
                {
                    ctx.push_raw('\n');
                }
            }
        }
    }
}

#[inline]
fn release_element(element: &mut Element<'_>) {
    drop(std::mem::replace(element, Element::LineBreak));
}

pub(crate) fn render_elements_releasing(
    ctx: &mut HtmlContext,
    elements: &mut Vec<Element<'_>>,
) {
    debug!(
        "Rendering and releasing elements (length {})",
        elements.len()
    );

    let mut index = 0;
    let mut previous = PreviousElementSummary::default();
    while index < elements.len() {
        crate::work::record_work(1);
        match &elements[index] {
            Element::Text(_) => {
                let legacy = ctx.layout().legacy();
                let run_start = index;
                let mut run_end = index;
                while matches!(elements.get(run_end + 1), Some(Element::Text(_))) {
                    run_end += 1;
                }
                let next_is_table = legacy
                    && matches!(elements.get(run_end + 1), Some(Element::Table(_)));
                let next_is_collapsible = legacy
                    && matches!(
                        elements.get(run_end + 1),
                        Some(Element::Collapsible { .. })
                    );
                let starts_with_newline = matches!(
                    &elements[index],
                    Element::Text(text) if text.starts_with('\n')
                );
                let run_has_content = elements[index..=run_end].iter().any(
                    |element| matches!(element, Element::Text(text) if !text.is_empty()),
                );
                let mut run = String::new();
                while index <= run_end {
                    let Element::Text(text) = &elements[index] else {
                        unreachable!();
                    };
                    run.push_str(text);
                    index += 1;
                }
                render_text_run(
                    ctx,
                    run,
                    previous,
                    next_is_table,
                    next_is_collapsible,
                    starts_with_newline,
                    run_has_content,
                );
                for slot in &mut elements[run_start..=run_end] {
                    release_element(slot);
                }
                previous = PreviousElementSummary::other();
            }
            Element::BibliographyBlock {
                index: bib_index,
                title,
                ..
            } if ctx.layout().legacy() => {
                if let Some(bibliography) = ctx.get_bibliography(*bib_index) {
                    let title = title.ref_map(|s| s.as_ref().as_ref());
                    let title_default = ctx
                        .handle()
                        .get_message(ctx.language(), "bibliography-block-title");
                    let title_ref: &str = title.map_or(title_default, |v| v);

                    let trailing =
                        match wikidot_bibliography_residual_crossing(bibliography) {
                            Some(WikidotBibliographyResidualCrossing::OuterTable) => {
                                elements.get(index + 1).and_then(|next| match next {
                                    Element::Container(container)
                                        if container.ctype()
                                            == ContainerType::Paragraph =>
                                    {
                                        Some(WikidotBibliographyTrailing::InsideBibitems(
                                            next,
                                        ))
                                    }
                                    _ => None,
                                })
                            }
                            Some(WikidotBibliographyResidualCrossing::OuterList) => {
                                elements.get(index + 1).and_then(|next| match next {
                                    Element::Container(container)
                                        if container.ctype()
                                            == ContainerType::Paragraph =>
                                    {
                                        Some(WikidotBibliographyTrailing::AfterBibitems(
                                            next,
                                        ))
                                    }
                                    _ => None,
                                })
                            }
                            None => None,
                        };
                    let consumes_trailing = trailing.is_some();
                    let next_previous = if consumes_trailing {
                        PreviousElementSummary::from_element(elements.get(index + 1))
                    } else {
                        PreviousElementSummary::from_element(elements.get(index))
                    };

                    let title_arg = if title_ref
                        == crate::tree::WIKIDOT_EXPLICIT_EMPTY_LABEL_MARKER
                        || bibliography.wikidot_empty_title()
                    {
                        Some("")
                    } else if title_ref.is_empty() {
                        None
                    } else {
                        Some(title_ref)
                    };
                    render_wikidot_bibliography(ctx, title_arg, bibliography, trailing);
                    let end = index + usize::from(consumes_trailing);
                    for release_index in index..=end {
                        release_element(&mut elements[release_index]);
                    }
                    index = end + 1;
                    previous = next_previous;
                } else {
                    let next_previous =
                        PreviousElementSummary::from_element(elements.get(index));
                    render_element(ctx, &elements[index]);
                    release_element(&mut elements[index]);
                    index += 1;
                    previous = next_previous;
                }
                continue;
            }
            _ => {
                ctx.set_wikidot_prev_sibling_is_table(previous.table);
                let next_previous =
                    PreviousElementSummary::from_element(elements.get(index));
                let needs_separator = ctx.layout().legacy()
                    && wikidot_needs_element_separator(
                        &elements[index],
                        elements.get(index + 1),
                    );
                render_element(ctx, &elements[index]);
                if needs_separator {
                    ctx.push_raw('\n');
                }
                release_element(&mut elements[index]);
                index += 1;
                previous = next_previous;
            }
        }
    }
}

#[test]
fn wikidot_separates_adjacent_horizontal_rules_with_a_text_newline() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = crate::tokenize("----\n----");
    let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        HtmlRender.render(&tree, &page_info, &settings).body,
        "<hr>\n<hr>",
    );
}

#[test]
fn wikidot_break_edge_whitespace_matches_live_and_php() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        AttributeMap, ListType, SyntaxTree, Table, TableCell, TableRow, TableType,
    };
    use std::borrow::Cow;
    use std::num::NonZeroU32;

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let mut source = source.to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    assert_eq!(
        render("|| a [[ul]][[li]]x[[/li]][[/ul]] _\n _ ||\n|| c ||\n"),
        "<table class=\"wiki-content-table\">\n<tr>\n<td>a\n<ul>\n<li>x</li>\n</ul>\n<br />\n_</td>\n</tr>\n<tr>\n<td>c</td>\n</tr>\n</table>",
    );
    assert_eq!(
        render("|| a b _\n _ ||\n"),
        "<table class=\"wiki-content-table\">\n<tr>\n<td>a b<br />\n_</td>\n</tr>\n</table>",
    );
    assert_eq!(
        render("[[ul]]\n[[li]]a _\n b[[/li]]\n[[/ul]]\n"),
        "<ul>\n<li>a<br />\nb</li>\n</ul><br />\n",
    );
    assert_eq!(render("* a _\n b\n"), "<ul>\n<li>a<br />\nb</li>\n</ul>",);
    assert_eq!(
        render("[[span]]a _\n[[/span]] b\n"),
        "<p><span>a<br /></span> b</p>",
    );
    assert_eq!(render("a _\n\u{3000}b\n"), "<p>a<br />\n\u{3000}b</p>");

    let list_el = Element::List {
        ltype: ListType::Bullet,
        items: Box::new(vec![ListItem::Elements {
            elements: Box::new(vec![
                Element::Text(Cow::Borrowed("a")),
                Element::LineBreak,
                Element::Text(Cow::Borrowed(" ")),
                Element::Text(Cow::Borrowed(" b")),
            ]),
            attributes: AttributeMap::new(),
        }]),
        attributes: AttributeMap::new(),
        wikidot_explicit_block: false,
        wikidot_marker_head_spawn: false,
        wikidot_unclosed: false,
    };
    let cell = TableCell {
        header: false,
        column_span: NonZeroU32::new(1).unwrap(),
        align: None,
        attributes: AttributeMap::new(),
        elements: vec![
            list_el.clone(),
            Element::LineBreak,
            Element::Text(Cow::Borrowed(" ")),
            Element::Text(Cow::Borrowed(" _")),
        ],
    };
    let tree = SyntaxTree {
        elements: vec![Element::Table(Box::new(Table {
            table_type: TableType::Simple,
            rows: vec![TableRow {
                attributes: AttributeMap::new(),
                cells: vec![cell],
            }],
            attributes: AttributeMap::new(),
        }))],
        ..SyntaxTree::default()
    };
    assert_eq!(
        HtmlRender.render(&tree, &page_info, &settings).body,
        "<table class=\"wiki-content-table\">\n<tr>\n<td><ul>\n<li>a<br />\nb</li>\n</ul>\n<br />\n_</td>\n</tr>\n</table>",
    );
}

#[test]
fn wikidot_list_inline_collapsible_tail_trims_leading_space_after_paragraph() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |source: &str| {
        let mut source = source.to_owned();
        crate::preprocess(&mut source);
        let tokenization = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let cases = [
        (
            "list-div-05-plain-tail",
            "* lead [[collapsible]]x[[/collapsible]] tail",
            "</li>
</ul><p>x</p>
tail",
        ),
        (
            "list-div-05-bold-tail",
            "* lead [[collapsible]]x[[/collapsible]] **tail**",
            "</li>
</ul><p>x</p>
<strong>tail</strong>",
        ),
        (
            "center-quote-03-plain-tail",
            "= lead [[collapsible]]x[[/collapsible]] tail",
            "<div class=\"collapsible-block-content\"><p>x</p></div></div></div>\ntail",
        ),
        (
            "center-quote-03-bold-tail",
            "= lead [[collapsible]]x[[/collapsible]] **tail**",
            "<div class=\"collapsible-block-content\"><p>x</p></div></div></div>\n<strong>tail</strong>",
        ),
        (
            "center-quote-08-plain-tail",
            "> lead [[collapsible]]x[[/collapsible]] tail",
            "<div class=\"collapsible-block-content\"><p>x</p></div></div></div>\ntail</blockquote>",
        ),
        (
            "center-quote-08-bold-tail",
            "> lead [[collapsible]]x[[/collapsible]] **tail**",
            "<div class=\"collapsible-block-content\"><p>x</p></div></div></div>\n<strong>tail</strong></blockquote>",
        ),
    ];

    for (case_id, input, suffix) in cases {
        let html = render(input);
        assert!(html.ends_with(suffix), "case {case_id}: {html:?}");
    }
    for (case_id, input, prefix) in [
        (
            "center-quote-08-lead-newline",
            "> lead [[collapsible]]x[[/collapsible]] tail",
            "<blockquote>lead\n<div class=\"collapsible-block\">",
        ),
        (
            "center-quote-08-bold-lead-newline",
            "> lead [[collapsible]]x[[/collapsible]] **tail**",
            "<blockquote>lead\n<div class=\"collapsible-block\">",
        ),
        (
            "center-quote-02-control",
            "= [[collapsible]]x[[/collapsible]]",
            "<p style=\"text-align: center;\"></p><div class=\"collapsible-block\">",
        ),
        (
            "center-quote-07-control",
            "> [[collapsible]]x[[/collapsible]]",
            "<blockquote><div class=\"collapsible-block\">",
        ),
    ] {
        let html = render(input);
        assert!(html.starts_with(prefix), "case {case_id}: {html:?}");
    }
}

#[test]
fn wikidot_inline_collapsible_separates_adjacent_bare_text() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    let render_wikidot = |input: &str| {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = input.to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{input:?}: {errors:#?}");
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    let standalone = render_wikidot(
        "[[collapsible show=\"Empty\"]][[/collapsible]]\n\nBefore [[collapsible show=\"Inline\"]]mid[[/collapsible]] after",
    );
    assert!(
        standalone
            .contains("</div></div></div>\nBefore\n<div class=\"collapsible-block\">"),
        "{standalone}",
    );
    assert!(
        standalone.ends_with("</div></div></div>\nafter"),
        "{standalone}",
    );

    let in_div = render_wikidot(
        "[[div]]\n[[collapsible show=\"Empty\"]][[/collapsible]]\n\nBefore [[collapsible show=\"Inline\"]]mid[[/collapsible]] after\n[[/div]]",
    );
    assert!(
        in_div.contains("</div></div></div>\nBefore\n<div class=\"collapsible-block\">"),
        "{in_div}",
    );
    assert!(
        in_div.ends_with("</div></div></div>\nafter</div>"),
        "{in_div}",
    );

    let no_space =
        render_wikidot("Before[[collapsible show=\"Inline\"]]mid[[/collapsible]]after");
    assert!(
        no_space.starts_with("Before\n<div class=\"collapsible-block\">"),
        "{no_space}",
    );
    assert!(
        no_space.ends_with("</div></div></div>\nafter"),
        "{no_space}",
    );

    let formatted = render_wikidot(
        "**Before** [[collapsible show=\"Inline\"]]mid[[/collapsible]] //after//",
    );
    assert!(
        formatted
            .starts_with("<strong>Before</strong>\n<div class=\"collapsible-block\">"),
        "{formatted}",
    );
    assert!(
        formatted.ends_with("</div></div></div><em>after</em>"),
        "{formatted}",
    );
}

#[test]
fn wikidot_tabview_separates_trailing_unparsed_tab_with_newline() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = concat!(
        "[[tabview]]\n",
        "[[tab A & B <C> \"D\"]]\nBody 1\n[[/tab]]\n",
        "[[tab **Bold** //Italic//]]\nBody 2\n[[/tab]]\n",
        "[[tab ]]\nBody 3\n[[/tab]]\n",
        "[[/tabview]]",
    )
    .to_owned();
    crate::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = crate::tokenize(&source);
    let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert!(
        html.contains(
            "<div id=\"wiki-tab-0-1\" style=\"display:none\"><p>Body 2</p></div>\n[[tab ]]<br />\nBody 3<br />\n[[/tab]]</div>"
        ),
        "{html}",
    );
}

#[test]
fn wikidot_root_collapsible_does_not_emit_trailing_br_at_eof() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source =
        "[[collapsible show=\"+ x\" hide=\"- y\"]]\nbody\n[[/collapsible]]\n".to_owned();
    crate::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = crate::tokenize(&source);
    let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
    assert!(errors.is_empty(), "{errors:#?}");

    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert!(
        html.ends_with("</div></div></div>"),
        "unexpected trailing markup: {html:?}",
    );
}

pub fn render_element(ctx: &mut HtmlContext, element: &Element) {
    crate::work::record_work(1);
    macro_rules! ref_cow {
        ($input:expr) => {
            $input.ref_map(|s| s.as_ref())
        };
    }
    macro_rules! ref_boxed_cow {
        ($input:expr) => {
            $input.ref_map(|s| s.as_ref().as_ref())
        };
    }

    debug!("Rendering element '{}'", element.name());

    match element {
        Element::Container(container) => render_container(ctx, container),
        Element::Module(module) => render_module(ctx, module),
        Element::Text(text) => ctx.push_escaped_text(text),
        Element::LiteralText(text) => {
            if ctx.layout().legacy() && text.contains('\u{a0}') {
                let mut escaped = String::new();
                crate::render::html::escape::escape_wikidot_text_content(
                    &mut escaped,
                    text,
                );
                ctx.push_raw_str(&escaped.replace("&#160;", "&nbsp;"));
            } else {
                ctx.push_escaped_text(text);
            }
        }
        Element::Raw(text) => render_wikitext_raw(ctx, text),
        Element::AngleRaw(text) => render_wikitext_angle_raw(ctx, text),
        Element::Form(text) => render_form_line(ctx, text),
        Element::Variable(name) => render_variable(ctx, name),
        Element::Email(email) => render_email(ctx, email),
        Element::EmailDescribed {
            email,
            label,
            details,
        } => render_email_described(
            ctx,
            email,
            label,
            details.claimed_placeholder,
            &details.newline_placeholders,
        ),
        Element::Delayed(delayed) => {
            if !delayed.is_invisible_boundary() {
                panic!("unbound delayed element reached the HTML renderer")
            }
        }
        Element::ContentSeparator => {
            if ctx.layout().legacy() {
                ctx.push_raw_str(
                    r#"<div class="content-separator" style="display: none:"></div>"#,
                );
            }
        }
        Element::Table(table) => render_table(ctx, table),
        Element::TabView(tabs) => render_tabview(ctx, tabs),
        Element::StandaloneButton(button) => render_standalone_button(ctx, button),
        Element::SocialButtons(social) => render_social_buttons(ctx, social),
        Element::EmbedVideo(embed_video) => render_embed_video(ctx, embed_video),
        Element::Gallery(gallery) => render_gallery(ctx, gallery),
        Element::Anchor {
            elements,
            attributes,
            target,
        } => render_anchor(ctx, elements, attributes, *target),
        Element::AnchorName(name) => render_anchor_target(ctx, name),
        Element::Link {
            ltype,
            link,
            label,
            target,
        } => render_link(ctx, link, label, *target, *ltype),
        Element::FileLink { file, label } => render_file_link(ctx, file, label),
        Element::Image(image) => render_image(
            ctx,
            &image.source,
            &image.link,
            image.alignment,
            &image.attributes,
            image.target,
        ),
        Element::Audio {
            source,
            alignment,
            attributes,
        } => render_audio(ctx, source, *alignment, attributes),
        Element::Video {
            source,
            alignment,
            attributes,
        } => render_video(ctx, source, *alignment, attributes),
        Element::List {
            ltype,
            items,
            attributes,
            wikidot_unclosed,
            ..
        } => render_list(ctx, *ltype, items, attributes, *wikidot_unclosed),
        Element::DefinitionList(items) => render_definition_list(ctx, items),
        Element::RadioButton {
            name,
            checked,
            attributes,
        } => render_radio_button(ctx, name, *checked, attributes),
        Element::CheckBox {
            checked,
            attributes,
        } => render_checkbox(ctx, *checked, attributes),
        Element::Collapsible(collapsible) => render_collapsible(
            ctx,
            Collapsible {
                elements: &collapsible.elements,
                unfolded_tail_start: collapsible.unfolded_tail_start,
                wikidot_label_spans: &collapsible.wikidot_label_spans,
                wikidot_bottom_label_spans: collapsible
                    .wikidot_bottom_label_spans
                    .as_deref(),
                wikidot_block_open_elements: &collapsible.wikidot_block_open_elements,
                attributes: &collapsible.attributes,
                start_open: collapsible.start_open,
                show_text: ref_cow!(&collapsible.show_text),
                hide_text: ref_cow!(&collapsible.hide_text),
                show_top: collapsible.show_top,
                show_bottom: collapsible.show_bottom,
            },
        ),
        Element::WikidotBlockFrame(frame) => render_block_frame(
            ctx,
            BlockFrame {
                attributes: &frame.attributes,
                children: &frame.children,
                collapsible_link: frame.collapsible_link.as_ref(),
                omit_close: frame.omit_close,
            },
        ),
        Element::TableOfContents { align, attributes } => {
            render_table_of_contents(ctx, *align, attributes)
        }
        Element::Footnote(reference) => {
            render_footnote(ctx, reference.index, reference.broke_anchor)
        }
        Element::FootnoteBlock {
            title,
            hide,
            wikidot_wrappers,
            ..
        } => {
            if (ctx.layout().legacy() || !*hide) && !ctx.footnotes().is_empty() {
                render_footnote_block(ctx, ref_boxed_cow!(title), wikidot_wrappers);
            }
        }
        Element::BibliographyCite {
            label,
            brackets,
            inline,
        } => render_bibcite(ctx, label, *brackets, *inline),
        Element::BibliographyBlock { index, title, hide } => {
            if ctx.layout().legacy() || !*hide {
                if let Some(bibliography) = ctx.get_bibliography(*index) {
                    let title = title.ref_map(|s| s.as_ref().as_ref());
                    render_bibliography(ctx, title, *index, bibliography);
                } else {
                    warn!("Missing bibliography for bibliography block index {index}");
                    let message = ctx
                        .handle()
                        .get_message(ctx.language(), "bibliography-block-not-found");
                    ctx.html()
                        .span()
                        .attr(attr!("class" => "wj-error-inline"))
                        .inner(|ctx| ctx.push_escaped_text(message));
                }
            }
        }
        Element::User { name, show_avatar } => render_user(ctx, name, *show_avatar),
        Element::Date {
            value,
            format,
            hover,
        } => render_date(ctx, **value, ref_boxed_cow!(format), *hover),
        Element::Color {
            color,
            background,
            elements,
            ..
        } => render_color(ctx, color, *background, elements),
        Element::Code(code_block) => {
            let CodeBlock {
                contents,
                language,
                name,
                show_lines,
                show_link,
                wikidot_block_open_elements,
                wikidot_label_spans,
                wikidot_code_format_wrappers,
            } = code_block.as_ref();
            render_code(
                ctx,
                ref_cow!(language),
                contents,
                CodeDisplay {
                    name: ref_cow!(name),
                    show_lines: show_lines.unwrap_or(true),
                    show_link: show_link.unwrap_or(true),
                },
                wikidot_block_open_elements,
                wikidot_label_spans,
                wikidot_code_format_wrappers,
            );
        }
        Element::Math(math) => render_math_block(
            ctx,
            self::math::MathBlockRender {
                assigned_index: ctx
                    .wikidot_equation_number(std::ptr::from_ref(element) as usize),
                name: ref_cow!(&math.name),
                latex_source: &math.latex_source,
                environment: ref_cow!(&math.environment),
                open_elements: &math.wikidot_block_open_elements,
                label_spans: &math.wikidot_label_spans,
                suppress_number: false,
                capture_eq: math.wikidot_capture_eq,
            },
        ),
        Element::MathInline { latex_source } => render_math_inline(ctx, latex_source),
        Element::EquationReference(name) => render_equation_reference(ctx, name),
        Element::Embed(embed) => render_embed(ctx, embed),
        Element::Html {
            contents,
            attributes,
        } => render_html(ctx, contents, attributes),
        Element::Iframe { url, attributes } => render_iframe(ctx, url, attributes),
        Element::Include(include) => render_include(
            ctx,
            &include.location,
            &include.variables,
            &include.elements,
        ),
        Element::Style(css) => render_style(ctx, css),
        Element::LineBreak => render_line_break(ctx),
        Element::LineBreaks(amount) => {
            let amount = amount.get();
            for _ in 0..amount {
                render_line_break(ctx);
            }
        }
        Element::ClearFloat(clear_float) => render_clear_float(ctx, *clear_float),
        Element::HorizontalRule => {
            ctx.html().hr();
        }
        Element::Partial(partial) => render_partial(ctx, partial),
    }
}

fn render_line_break(ctx: &mut HtmlContext) {
    ctx.html().br();
    if ctx.layout().legacy() {
        ctx.push_raw('\n');
    }
}

#[test]
fn html_render_tolerates_partial_elements() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{AttributeMap, ListItem, PartialElement, SyntaxTree};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let tree = SyntaxTree {
        elements: vec![Element::Partial(PartialElement::ListItem(
            ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Box::new(vec![Element::Text(cow!("partial"))]),
            },
        ))],
        ..SyntaxTree::default()
    };

    let output = HtmlRender.render(&tree, &page_info, &settings);
    assert!(output.body.contains("partial"));
}

#[test]
fn wikidot_layout_preserves_the_text_node_after_a_line_break() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = crate::tokenize("A\nB");
    let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
    assert!(errors.is_empty(), "{errors:?}");

    let output = HtmlRender.render(&tree, &page_info, &settings);
    assert_eq!(output.body, "<p>A<br />\nB</p>");
}

/// Live-pinned against P5 (`p5-opaque-audit-20261208-135353-b3e40dfd`, rev 0 / 1548881482):
/// `p15_embed_inline_rejected` and `p16_embed_inline_case_attr`.
#[test]
fn wikidot_separates_paragraph_and_embed_error_block_with_newline() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    let render = |source: &str| {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut text = source.to_owned();
        crate::preprocess_for_layout(&mut text, Layout::Wikidot);
        let tokenization = crate::tokenize(&text);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };

    assert_eq!(
        render("Before [[embed]]<script>alert(1)</script>[[/embed]] after"),
        "<p>Before</p>\n<div class=\"error-block\">Sorry, no match for the embedded content.</div>\nafter",
    );
    assert_eq!(
        render(
            "Before [[EMBED]]<iframe src=\"https://example.com/e\" width=\"100\" data-onclick=\"x\"></iframe>[[/EmBeD]] after"
        ),
        "<p>Before</p>\n<div class=\"error-block\">Sorry, no match for the embedded content.</div>\nafter",
    );
}

fn render_partial(ctx: &mut HtmlContext, partial: &PartialElement) {
    warn!(
        "Encountered partial element during rendering: {}",
        partial.name()
    );

    match partial {
        PartialElement::WikidotBlockClose(
            WikidotBlockCloseKind::CollapsibleCrossedBottom { hide_text, .. },
        ) if ctx.rendering_wikidot_bibliography() || ctx.wikidot_tabview_depth() > 0 => {
            ctx.push_raw_str("</div>");
            ctx.html()
                .div()
                .attr(attr!("class" => "collapsible-block-unfolded-link"))
                .inner(|ctx| {
                    render_wikidot_frame_link(
                        ctx,
                        hide_text.as_deref().map(|text| &**text),
                        false,
                        &[],
                    )
                });
            for _ in 0..2 {
                ctx.push_raw_str("</div>");
            }
        }
        PartialElement::WikidotBlockClose(kind)
            if ctx.rendering_wikidot_bibliography()
                || ctx.wikidot_tabview_depth() > 0 =>
        {
            for _ in 0..kind.rendered_frames() {
                ctx.push_raw_str("</div>");
            }
        }
        PartialElement::WikidotEmptyInlineOwner
        | PartialElement::WikidotBlockOpen(_)
        | PartialElement::WikidotBlockClose(_)
        | PartialElement::InlineSizeOpen(..)
        | PartialElement::InlineSizeClose(_)
        | PartialElement::InlineSpanOpen(..)
        | PartialElement::InlineSpanClose(_)
        | PartialElement::InlineFormatOpen(_)
        | PartialElement::InlineFormatClose(_)
        | PartialElement::InlineColorOpen(..)
        | PartialElement::InlineColorClose
        | PartialElement::InlineAnchorOpen(..)
        | PartialElement::InlineAnchorClose(_) => {}
        PartialElement::WikidotEquationNumber(index, open_elements) => {
            render_wikidot_equation_number(ctx, *index, open_elements)
        }
        PartialElement::ListItem(ListItem::Elements { elements, .. }) => {
            render_elements(ctx, elements)
        }
        PartialElement::ListItem(ListItem::SubList { element }) => {
            render_element(ctx, element)
        }
        PartialElement::TableRow(row) => {
            for cell in &row.cells {
                render_elements(ctx, &cell.elements);
            }
        }
        PartialElement::TableCell(cell) => render_elements(ctx, &cell.elements),
        PartialElement::WikidotFoster(elements) => render_elements(ctx, elements),
        PartialElement::WikidotCollapsibleTail(elements) => {
            render_elements(ctx, elements)
        }
        PartialElement::WikidotCollapsibleHeadingEnd => {}
        PartialElement::Tab(tab) => {
            if !tab.label.is_empty() {
                ctx.html().span().contents(&tab.label);
                if !tab.elements.is_empty() {
                    ctx.push_escaped_text(" ");
                }
            }
            render_elements(ctx, &tab.elements);
        }
        PartialElement::RubyText(ruby_text) => render_elements(ctx, &ruby_text.elements),
    }
}

#[cfg(test)]
mod targeted_element_tests {
    use crate::data::PageInfo;
    use crate::delayed::DelayedElement;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{Element, PartialElement, SyntaxTree};

    #[test]
    fn bibliography_fallback_and_partial_tails_render() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tree = SyntaxTree {
            elements: vec![
                Element::BibliographyBlock {
                    index: 0,
                    title: None,
                    hide: false,
                },
                Element::Partial(PartialElement::WikidotCollapsibleTail(Box::new(vec![
                    Element::Text(cow!("tail")),
                ]))),
                Element::Partial(PartialElement::WikidotCollapsibleHeadingEnd),
                Element::Partial(PartialElement::WikidotFoster(Box::new(vec![
                    Element::Text(cow!("foster")),
                ]))),
                Element::LiteralText(cow!("literal")),
            ],
            ..SyntaxTree::default()
        };
        let output = HtmlRender.render(&tree, &page_info, &settings);
        assert!(output.body.contains("tail"), "{}", output.body);
        assert!(output.body.contains("foster"), "{}", output.body);
        assert!(output.body.contains("literal"), "{}", output.body);
    }

    #[test]
    #[should_panic(expected = "unbound delayed element reached the HTML renderer")]
    fn unbound_delayed_element_panics() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tree = SyntaxTree {
            elements: vec![Element::Delayed(DelayedElement::runtime_text("x"))],
            ..SyntaxTree::default()
        };
        let _ = HtmlRender.render(&tree, &page_info, &settings);
    }

    #[test]
    fn bibliography_residual_crossings_with_non_paragraph_following_elements() {
        use crate::tree::{
            AttributeMap, Bibliography, BibliographyList, ListType, Table, TableType,
        };

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut table_bibliography = Bibliography::new();
        table_bibliography.add_residual(Element::Table(Box::new(Table {
            table_type: TableType::Simple,
            attributes: AttributeMap::new(),
            rows: Vec::new(),
        })));
        let mut list_bibliography = Bibliography::new();
        list_bibliography.add_residual(Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
            items: Box::new(Vec::new()),
        });
        let mut bibliographies = BibliographyList::new();
        bibliographies.push(table_bibliography);
        bibliographies.push(list_bibliography);
        let tree = SyntaxTree {
            elements: vec![
                Element::BibliographyBlock {
                    index: 0,
                    title: None,
                    hide: false,
                },
                Element::Text(cow!("after table")),
                Element::BibliographyBlock {
                    index: 1,
                    title: None,
                    hide: false,
                },
                Element::Text(cow!("after list")),
            ],
            bibliographies,
            ..SyntaxTree::default()
        };
        let output = HtmlRender.render(&tree, &page_info, &settings);
        assert!(output.body.contains("after table"), "{}", output.body);
        assert!(output.body.contains("after list"), "{}", output.body);
    }
}
