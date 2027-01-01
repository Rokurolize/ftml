/*
 * render/html/element/footnotes.rs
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
use crate::render::text::TextRender;
use crate::tree::{
    BibliographyScopeWrapper, ContainerType, FootnoteRenderTier, HtmlTag,
    wikidot_footnote_empty_raw_shadow, wikidot_footnote_separator_space,
    wikidot_footnote_tiers,
};
use std::num::NonZeroUsize;

pub fn render_footnote(ctx: &mut HtmlContext, index: usize, broke_anchor: bool) {
    debug!("Rendering footnote reference");

    let Some(index) = NonZeroUsize::new(index) else {
        render_missing_footnote(ctx, index);
        return;
    };
    let id = str!(index);

    let footnote_string = ctx.handle().get_message(ctx.language(), "footnote");
    let label = format!("{footnote_string} {index}.");

    let Some(contents) = ctx.get_footnote(index) else {
        render_missing_footnote(ctx, index.get());
        return;
    };

    if ctx.layout() == Layout::Wikidot {
        let reference_id = format!("footnoteref-{index}");
        let footnote_id = format!("footnote-{index}");
        let onclick = format!("WIKIDOT.page.utils.scrollToReference('{footnote_id}')");
        let emit_anchor = |ctx: &mut HtmlContext| {
            ctx.html()
                .a()
                .attr(attr!(
                    "id" => &reference_id,
                    "href" => "javascript:;",
                    "class" => "footnoteref",
                ))
                .attr_wikidot_attribute("onclick", &onclick)
                .contents(&id);
        };
        if broke_anchor {
            emit_anchor(ctx);
        } else {
            ctx.html()
                .sup()
                .attr(attr!("class" => "footnoteref"))
                .inner(emit_anchor);
        }
        return;
    }

    let tooltip_text = (!contents.iter().all(|element| {
        !matches!(element, Element::Partial(_)) && element.paragraph_safe()
    }))
    .then(|| TextRender.render_partial(contents, ctx.info(), ctx.settings(), 0));

    if tooltip_text.is_none() && !ctx.enter_footnote_ref(index.get()) {
        render_missing_footnote(ctx, index.get());
        return;
    }

    ctx.html()
        .span()
        .attr(attr!("class" => "wj-footnote-ref"))
        .inner(|ctx| {
            ctx.html()
                .element("wj-footnote-ref-marker")
                .attr(attr!(
                    "class" => "wj-footnote-ref-marker",
                    "role" => "link",
                    "aria-label" => &label,
                    "data-id" => &id,
                ))
                .contents(&id);

            ctx.html()
                .span()
                .attr(attr!(
                    "class" => "wj-footnote-ref-tooltip",
                    "aria-hidden" => "true",
                ))
                .inner(|ctx| {
                    ctx.html()
                        .span()
                        .attr(attr!("class" => "wj-footnote-ref-tooltip-label"))
                        .contents(&label);

                    ctx.html()
                        .span()
                        .attr(attr!("class" => "wj-footnote-ref-contents"))
                        .inner(|ctx| match tooltip_text.as_deref() {
                            Some(text) => render_tooltip_text(ctx, text),
                            None => {
                                let guard = ctx.footnote_entry_guard(index.get());
                                if guard.is_active() {
                                    render_elements(ctx, contents);
                                }
                            }
                        });
                });
        });
    if tooltip_text.is_none() {
        ctx.exit_footnote_ref(index.get());
    }
}

fn render_missing_footnote(ctx: &mut HtmlContext, index: usize) {
    warn!("Footnote index out of bounds from gathered footnote list: {index}");
    let message = ctx
        .handle()
        .get_message(ctx.language(), "footnote-cite-not-found");

    ctx.html()
        .span()
        .attr(attr!("class" => "wj-error-inline"))
        .inner(|ctx| ctx.push_escaped_text(message));
}

fn render_tooltip_text(ctx: &mut HtmlContext, text: &str) {
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            ctx.html().br();
        }
        ctx.push_escaped_text(line);
    }
}

pub fn render_footnote_block(
    ctx: &mut HtmlContext,
    title: Option<&str>,
    wrappers: &[BibliographyScopeWrapper<'_>],
) {
    debug!(
        "Rendering footnote block (title {})",
        title.unwrap_or("<default>"),
    );

    let previous_inside_footnote = ctx.inside_footnote_block();
    ctx.set_inside_footnote_block(true);

    let title_default;
    let explicit_empty_title =
        title == Some(crate::tree::WIKIDOT_EXPLICIT_EMPTY_LABEL_MARKER);
    let title: &str = match title {
        Some(title) if !explicit_empty_title => title,
        Some(_) => "",
        None => {
            title_default = ctx
                .handle()
                .get_message(ctx.language(), "footnote-block-title");

            title_default
        }
    };

    if ctx.layout() == Layout::Wikidot {
        let title = (explicit_empty_title || !title.is_empty()).then_some(title);
        let tiers: Vec<Vec<FootnoteRenderTier>> = ctx
            .footnotes()
            .iter()
            .map(|contents| {
                if wrappers.is_empty() {
                    wikidot_footnote_tiers(contents)
                } else {
                    vec![FootnoteRenderTier::InsideFooter; contents.len()]
                }
            })
            .collect();
        ctx.html()
            .div()
            .attr(attr!("class" => "footnotes-footer"))
            .inner(|ctx| {
                if let Some(title) = title {
                    if wrappers.is_empty() {
                        ctx.html()
                            .div()
                            .attr(attr!("class" => "title"))
                            .contents(title);
                    } else {
                        ctx.html()
                            .div()
                            .attr(attr!("class" => "title"))
                            .inner(|ctx| {
                                render_wikidot_wrapped(ctx, wrappers, &mut |ctx| {
                                    ctx.push_escaped_text(title);
                                });
                            });
                    }
                }
                for (index, contents) in ctx.footnotes().iter().enumerate() {
                    let guard = ctx.footnote_entry_guard(index + 1);
                    let tiers = &tiers[index];
                    let display_index = index + 1;
                    let id = display_index.to_string();
                    let footnote_id = format!("footnote-{display_index}");
                    let onclick = format!(
                        "WIKIDOT.page.utils.scrollToReference('footnoteref-{display_index}')"
                    );
                    ctx.html()
                        .div()
                        .attr(attr!(
                            "class" => "footnote-footer",
                            "id" => &footnote_id,
                        ))
                        .inner(|ctx| {
                            let mut body = |ctx: &mut HtmlContext| {
                                ctx.html()
                                    .a()
                                    .attr(attr!(
                                        "href" => "javascript:;",
                                    ))
                                    .attr_wikidot_attribute("onclick", &onclick)
                                    .contents(&id);
                                ctx.push_raw('.');
                                if tiers.contains(&FootnoteRenderTier::InsideFooter) {
                                    let first_is_block = contents
                                        .iter()
                                        .zip(tiers)
                                        .find(|(_, element_tier)| {
                                            **element_tier
                                                == FootnoteRenderTier::InsideFooter
                                        })
                                        .is_some_and(|(element, _)| {
                                            wikidot_footnote_first_block(element)
                                        });
                                    if first_is_block {
                                        ctx.push_raw('\n');
                                    } else if wikidot_footnote_separator_space(
                                        contents, tiers,
                                    ) {
                                        ctx.push_raw(' ');
                                    }
                                }
                                render_wikidot_footnote_tier(
                                    ctx,
                                    contents,
                                    tiers,
                                    FootnoteRenderTier::InsideFooter,
                                );
                            };
                            if guard.is_active() {
                                if wrappers.is_empty() {
                                    body(ctx);
                                } else {
                                    render_wikidot_wrapped(ctx, wrappers, &mut body);
                                }
                            }
                        });
                    if guard.is_active() {
                        render_wikidot_footnote_tier(
                            ctx,
                            contents,
                            tiers,
                            FootnoteRenderTier::AfterFooter,
                        );
                    }
                }
            });
        for (index, contents) in ctx.footnotes().iter().enumerate() {
            let guard = ctx.footnote_entry_guard(index + 1);
            if guard.is_active() {
                render_wikidot_footnote_tier(
                    ctx,
                    contents,
                    &tiers[index],
                    FootnoteRenderTier::AfterFootnotesBox,
                );
            }
        }
    } else {
        ctx.html()
            .div()
            .attr(attr!("class" => "wj-footnote-list"))
            .inner(|ctx| {
                ctx.html()
                    .div()
                    .attr(attr!("class" => "wj-title"))
                    .contents(title);

                ctx.html().ol().inner(|ctx| {
                    for (index, contents) in ctx.footnotes().iter().enumerate() {
                        let guard = ctx.footnote_entry_guard(index + 1);
                        let display_index = index + 1;
                        let id = &format!("{display_index}");

                        ctx.html()
                            .li()
                            .attr(attr!(
                                "class" => "wj-footnote-list-item",
                                "data-id" => id,
                            ))
                            .inner(|ctx| {
                                ctx.html()
                                    .element("wj-footnote-list-item-marker")
                                    .attr(attr!(
                                        "class" => "wj-footnote-list-item-marker",
                                        "type" => "button",
                                        "role" => "link",
                                    ))
                                    .inner(|ctx| {
                                        str_write!(ctx, "{display_index}");

                                        ctx.html()
                                            .span()
                                            .attr(attr!("class" => "wj-footnote-sep"))
                                            .inner(|ctx| ctx.push_raw('.'));
                                    });

                                if guard.is_active() {
                                    ctx.html()
                                        .div()
                                        .attr(attr!("class" => "wj-footnote-list-item-contents"))
                                        .contents(contents);
                                }
                            });
                    }
                });
            });
    }
    ctx.set_inside_footnote_block(previous_inside_footnote);
}

fn wikidot_footnote_first_block(element: &Element) -> bool {
    wikidot_footnote_block(element)
        || matches!(
            element,
            Element::Collapsible(_) | Element::WikidotBlockFrame { .. }
        )
}

fn wikidot_footnote_block(element: &Element) -> bool {
    match element {
        Element::Image(image) if image.alignment.is_some() => true,
        Element::Code(_)
        | Element::List { .. }
        | Element::Table(_)
        | Element::TabView(_)
        | Element::BibliographyBlock { .. } => true,
        Element::Container(container) => matches!(
            container.ctype(),
            ContainerType::Div
                | ContainerType::Blockquote
                | ContainerType::Note
                | ContainerType::Align(_)
                | ContainerType::Header(_)
        ),
        _ => false,
    }
}

fn render_wikidot_footnote_tier(
    ctx: &mut HtmlContext,
    contents: &[Element],
    tiers: &[FootnoteRenderTier],
    tier: FootnoteRenderTier,
) {
    let mut index = 0;
    let mut has_content = false;
    let mut prev_is_block = false;
    let mut prev_text_printable = false;
    while index < contents.len() {
        if tiers[index] != tier {
            index += 1;
            continue;
        }
        if wikidot_footnote_empty_raw_shadow(contents, tiers, index, tier) {
            index += 1;
            continue;
        }
        match &contents[index] {
            Element::Text(_) => {
                let mut run = String::new();
                while index < contents.len()
                    && tiers[index] == tier
                    && matches!(contents[index], Element::Text(_))
                {
                    let Element::Text(text) = &contents[index] else {
                        unreachable!();
                    };
                    run.push_str(text);
                    index += 1;
                }
                if prev_is_block {
                    if let Some(rest) = run.strip_prefix('\n') {
                        ctx.push_raw('\n');
                        ctx.push_escaped_text(rest.trim_start_matches([' ', '\t']));
                    } else {
                        ctx.push_raw('\n');
                        ctx.push_escaped_text(&run);
                    }
                } else {
                    ctx.push_escaped_text(&run);
                }
                has_content |= !run.is_empty();
                prev_is_block = false;
                prev_text_printable = run
                    .chars()
                    .any(|character| !matches!(character as u32, 0x00..=0x20));
            }
            element => {
                let is_block = wikidot_footnote_block(element);
                let paragraph = matches!(
                    element,
                    Element::Container(container)
                        if container.ctype() == ContainerType::Paragraph
                );
                if (is_block && has_content) || paragraph {
                    ctx.push_raw('\n');
                }
                if prev_text_printable && matches!(element, Element::DefinitionList(_)) {
                    ctx.push_raw('\n');
                }
                render_element(ctx, element);
                has_content = true;
                prev_is_block = is_block;
                prev_text_printable = false;
                index += 1;
            }
        }
    }
}

fn render_wikidot_wrapped(
    ctx: &mut HtmlContext,
    wrappers: &[BibliographyScopeWrapper<'_>],
    inner: &mut dyn FnMut(&mut HtmlContext),
) {
    let Some((wrapper, rest)) = wrappers.split_first() else {
        inner(ctx);
        return;
    };

    match wrapper {
        BibliographyScopeWrapper::Color { color, background } => {
            let property = if *background {
                "background-color"
            } else {
                "color"
            };
            let style = format!("{property}: {color}");
            ctx.html()
                .span()
                .attr(attr!("style" => &style))
                .inner(|ctx| render_wikidot_wrapped(ctx, rest, inner));
        }
        BibliographyScopeWrapper::Container { ctype, attributes } => {
            let tag_spec = ctype.html_tag(ctx.layout(), ctx);
            let mut tag = ctx.html().tag(tag_spec.tag());
            match &tag_spec {
                HtmlTag::Tag(_) => {
                    tag.attr(attr!(;; attributes));
                }
                HtmlTag::TagAndClass { class, .. } => {
                    tag.attr(attr!("class" => class;; attributes));
                }
                HtmlTag::TagAndStyle { style, .. } => {
                    tag.attr(attr!("style" => style;; attributes));
                }
                HtmlTag::TagAndId { id, .. } => {
                    tag.attr(attr!("id" => id;; attributes));
                }
            }
            tag.inner(|ctx| render_wikidot_wrapped(ctx, rest, inner));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{AttributeMap, ListItem};
    use std::borrow::Cow;

    #[test]
    fn footnote_render_tier_transitions_saturate_and_clamp() {
        assert_eq!(
            FootnoteRenderTier::InsideFooter.next(),
            FootnoteRenderTier::AfterFooter,
        );
        assert_eq!(
            FootnoteRenderTier::AfterFooter.next(),
            FootnoteRenderTier::AfterFootnotesBox,
        );
        assert_eq!(
            FootnoteRenderTier::AfterFootnotesBox.next(),
            FootnoteRenderTier::AfterFootnotesBox,
        );

        assert_eq!(
            FootnoteRenderTier::InsideFooter.at_least_after_footer(),
            FootnoteRenderTier::AfterFooter,
        );
        assert_eq!(
            FootnoteRenderTier::AfterFooter.at_least_after_footer(),
            FootnoteRenderTier::AfterFooter,
        );
        assert_eq!(
            FootnoteRenderTier::AfterFootnotesBox.at_least_after_footer(),
            FootnoteRenderTier::AfterFootnotesBox,
        );
    }

    #[test]
    fn wikidot_footnote_tiers_assign_footer_and_outer_tiers() {
        let frame_list = Element::List {
            ltype: crate::tree::ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![Element::WikidotBlockFrame(Box::new(
                    crate::tree::WikidotBlockFrameElement {
                        attributes: AttributeMap::new(),
                        children: vec![],
                        collapsible_link: None,
                        omit_close: false,
                        outer_close_eof: false,
                    },
                ))]),
                attributes: AttributeMap::new(),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let empty_list = Element::List {
            ltype: crate::tree::ListType::Bullet,
            items: Box::new(vec![]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let contents = vec![
            Element::Text(Cow::Borrowed("lead")),
            frame_list,
            Element::Text(Cow::Borrowed("between")),
            empty_list.clone(),
            Element::Text(Cow::Borrowed("outer-1")),
            empty_list,
            Element::Text(Cow::Borrowed("outer-2")),
        ];

        assert_eq!(
            wikidot_footnote_tiers(&contents),
            vec![
                FootnoteRenderTier::InsideFooter,
                FootnoteRenderTier::InsideFooter,
                FootnoteRenderTier::AfterFooter,
                FootnoteRenderTier::AfterFooter,
                FootnoteRenderTier::AfterFooter,
                FootnoteRenderTier::AfterFootnotesBox,
                FootnoteRenderTier::AfterFootnotesBox,
            ],
        );
    }

    #[test]
    fn wikidot_footnote_aligned_image_uses_block_newline() {
        use crate::data::PageInfo;
        use crate::layout::Layout;
        use crate::render::Render;
        use crate::render::html::HtmlRender;
        use crate::settings::{WikitextMode, WikitextSettings};

        let render = |source: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut preprocessed = source.to_owned();
            crate::preprocess_for_layout(&mut preprocessed, settings.layout);
            let tokenization = crate::tokenize(&preprocessed);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let float_left =
            render("[[footnote]][[f<image https://example.com/a.png]][[/footnote]]");
        assert!(
            float_left.contains("1</a>.\n<div class=\"image-container floatleft\">"),
            "{float_left:?}"
        );
        let centered =
            render("[[footnote]][[=image https://example.com/a.png]][[/footnote]]");
        assert!(
            centered.contains("1</a>.\n<div class=\"image-container aligncenter\">"),
            "{centered:?}"
        );
        let inline =
            render("[[footnote]][[image https://example.com/a.png]][[/footnote]]");
        assert!(
            inline.contains("1</a>. <img src=\"https://example.com/a.png\""),
            "{inline:?}"
        );
    }

    #[test]
    fn wikidot_footnote_block_separation_parity() {
        use crate::data::PageInfo;
        use crate::layout::Layout;
        use crate::render::Render;
        use crate::render::html::HtmlRender;
        use crate::settings::{WikitextMode, WikitextSettings};

        let render = |source: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut preprocessed = source.to_owned();
            crate::preprocess_for_layout(&mut preprocessed, settings.layout);
            let tokenization = crate::tokenize(&preprocessed);
            let (tree, _errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        let deflist = render("Intro[[footnote]]a\n\n: k : v[[/footnote]]");
        assert!(deflist.contains("1</a>. a\n<dl>"), "{deflist:?}");

        let empty_raw = render("Intro[[footnote]]a\n\n@@@@\n\nb[[/footnote]]");
        assert!(empty_raw.contains("1</a>. a\n<p>b</p>"), "{empty_raw:?}");
        assert!(!empty_raw.contains("<p></p>"), "{empty_raw:?}");

        let collapsible =
            render("[[footnote]][[collapsible]]x[[/collapsible]][[/footnote]]");
        assert!(
            collapsible.contains("1</a>.\n<div class=\"collapsible-block\">"),
            "{collapsible:?}"
        );

        let same_line = render(
            "[[ol]]\n[[li]]a[[footnote]]fn[[/footnote]][[/li]]\n[[/ol]][[footnoteblock]]",
        );
        assert!(
            same_line.contains("</ol><div class=\"footnotes-footer\">"),
            "{same_line:?}"
        );
        assert!(!same_line.contains("<br />"), "{same_line:?}");

        let own_line = render(
            "[[ol]]\n[[li]]a[[footnote]]fn[[/footnote]][[/li]]\n[[/ol]]\n[[footnoteblock]]",
        );
        assert!(
            own_line.contains("</ol><br />\n<div class=\"footnotes-footer\">"),
            "{own_line:?}"
        );
    }
}

#[cfg(test)]
mod targeted_footnote_tests {
    use super::*;
    use crate::data::{PageInfo, PageRef};
    use crate::layout::Layout;
    use crate::render::html::test_utils::context;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        AttributeMap, Container, Element, Heading, HeadingLevel, IncludeElement,
        ListItem, VariableMap, footnote_element_contains_frame,
        footnote_item_is_bare_marker, footnote_list_contains_frame,
    };
    use std::sync::LazyLock;

    fn wikidot_context<'a>(
        info: &'a PageInfo<'a>,
        settings: &'static WikitextSettings,
    ) -> HtmlContext<'a, 'static, 'static, 'static> {
        static HANDLE: crate::render::Handle = crate::render::Handle;
        static ELEMENTS: [Element<'static>; 0] = [];
        static FOOTNOTES: [Vec<Element<'static>>; 0] = [];
        static BIBLIOGRAPHIES: LazyLock<crate::tree::BibliographyList<'static>> =
            LazyLock::new(crate::tree::BibliographyList::new);
        HtmlContext::new(
            info,
            &HANDLE,
            settings,
            &ELEMENTS,
            &FOOTNOTES,
            &BIBLIOGRAPHIES,
            0,
        )
    }

    #[test]
    fn footnote_helpers_cover_missing_refs_tiers_and_wrappers() {
        let info = PageInfo::dummy();
        let mut ctx = context(&info);
        render_footnote(&mut ctx, 0, false);
        let output = crate::render::html::output::HtmlOutput::from(ctx);
        assert!(output.body.contains("error"), "{}", output.body);

        assert!(!wikidot_footnote_separator_space(
            &[Element::Text(cow!("x"))],
            &[FootnoteRenderTier::AfterFooter],
        ));
        let empty_paragraph = Element::Container(Box::new(Container::new(
            crate::tree::ContainerType::Paragraph,
            Vec::new(),
            AttributeMap::new(),
        )));
        assert!(!wikidot_footnote_separator_space(
            std::slice::from_ref(&empty_paragraph),
            &[FootnoteRenderTier::InsideFooter],
        ));
        let filled_paragraph = Element::Container(Box::new(Container::new(
            crate::tree::ContainerType::Paragraph,
            vec![Element::Text(cow!("x"))],
            AttributeMap::new(),
        )));
        assert!(wikidot_footnote_separator_space(
            &[filled_paragraph],
            &[FootnoteRenderTier::InsideFooter],
        ));
        assert!(!footnote_list_contains_frame(&Element::Text(cow!("x"))));
        assert!(!footnote_item_is_bare_marker(&ListItem::SubList {
            element: Box::new(Element::Text(cow!("x"))),
        }));
        assert!(!footnote_element_contains_frame(&Element::Include(
            Box::new(IncludeElement {
                paragraph_safe: true,
                variables: VariableMap::new(),
                location: PageRef::page_only("x"),
                elements: Vec::new(),
            }),
        )));

        static WIKIDOT: LazyLock<WikitextSettings> = LazyLock::new(|| {
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot)
        });
        let wrappers = [
            BibliographyScopeWrapper::Color {
                color: cow!("red"),
                background: true,
            },
            BibliographyScopeWrapper::Color {
                color: cow!("blue"),
                background: false,
            },
            BibliographyScopeWrapper::Container {
                ctype: crate::tree::ContainerType::Note,
                attributes: AttributeMap::new(),
            },
            BibliographyScopeWrapper::Container {
                ctype: crate::tree::ContainerType::Align(crate::tree::Alignment::Left),
                attributes: AttributeMap::new(),
            },
            BibliographyScopeWrapper::Container {
                ctype: crate::tree::ContainerType::Header(Heading {
                    level: HeadingLevel::One,
                    has_toc: true,
                }),
                attributes: AttributeMap::new(),
            },
        ];
        let mut ctx = wikidot_context(&info, &WIKIDOT);
        render_wikidot_wrapped(&mut ctx, &wrappers, &mut |ctx| {
            ctx.push_raw_str("body");
        });
        let output = crate::render::html::output::HtmlOutput::from(ctx);
        assert!(
            output.body.contains("background-color: red"),
            "{}",
            output.body
        );
        assert!(output.body.contains("color: blue"), "{}", output.body);
        assert!(output.body.contains("wiki-note"), "{}", output.body);
        assert!(output.body.contains("text-align: left"), "{}", output.body);
        assert!(output.body.contains(r#"id="toc0""#), "{}", output.body);
    }
}
