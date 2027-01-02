/*
 * render/text/elements.rs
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

use super::TextContext;
use crate::preproc::typography::{
    WIKIDOT_LEFT_GUILLEMET_SENTINEL, WIKIDOT_RIGHT_GUILLEMET_SENTINEL,
    WIKIDOT_STRIPPED_FFFD_SENTINEL, WIKIDOT_TYPOGRAPHY_NBSP_SENTINEL,
    wikidot_literal_typography_from_sentinel,
};
use crate::render::email::{
    wikidot_obfuscated_email, wikidot_obfuscated_email_claimed,
    wikidot_obfuscated_email_described,
};
use crate::tree::{
    ColorElement, ContainerType, DefinitionListItem, EMBED_NO_MATCH_MESSAGE, Element,
    Embed, EmbedFallback, ListItem, Module, PartialElement, TabViewItem,
};

pub fn render_elements(ctx: &mut TextContext, elements: &[Element]) {
    debug!("Rendering elements (length {})", elements.len());

    for element in elements {
        crate::work::record_work(1);
        render_element(ctx, element);
    }
}

pub fn render_element(ctx: &mut TextContext, element: &Element) {
    crate::work::record_work(1);
    debug!("Rendering element {}", element.name());

    match element {
        Element::Container(container) => {
            let mut invisible = false;
            let add_newlines = match container.ctype() {
                ContainerType::Hidden => return,

                ContainerType::Invisible => {
                    ctx.enable_invisible();
                    invisible = true;

                    false
                }

                ContainerType::Div
                | ContainerType::Paragraph
                | ContainerType::Blockquote
                | ContainerType::Header(_) => true,

                ContainerType::RubyText => {
                    ctx.push('(');
                    false
                }

                _ => false,
            };

            if add_newlines {
                ctx.add_newline();
            }

            render_elements(ctx, container.elements());

            if container.ctype() == ContainerType::RubyText {
                ctx.push(')');
            }

            if add_newlines {
                ctx.add_newline();
            }

            if invisible {
                ctx.disable_invisible();
            }
        }
        Element::Module(module) => {
            if let Module::HostFragment(fragment) = module.as_ref() {
                ctx.push_str(&fragment.source);
                if fragment.children.is_empty() {
                    if let Some(body) = &fragment.body {
                        ctx.push_str(body);
                    }
                } else {
                    render_elements(ctx, &fragment.children);
                }
                if let Some(closing_source) = &fragment.closing_source {
                    ctx.push_str(closing_source);
                }
            } else if ctx.settings().layout.legacy()
                && let Module::Runtime { name, .. } = module.as_ref()
                && !Module::is_wikidot_standard_runtime_name(name)
            {
                ctx.add_newline();
                ctx.push_str("[[module ");
                ctx.push_str(name);
                ctx.push_str(
                    "]] No such module, please check available modules and fix this page.",
                );
                ctx.add_newline();
            }
        }
        Element::Text(text)
        | Element::LiteralText(text)
        | Element::Raw(text)
        | Element::AngleRaw(text)
        | Element::Form(text) => {
            if text.chars().any(|ch| {
                matches!(
                    ch,
                    WIKIDOT_LEFT_GUILLEMET_SENTINEL
                        | WIKIDOT_RIGHT_GUILLEMET_SENTINEL
                        | WIKIDOT_TYPOGRAPHY_NBSP_SENTINEL
                        | WIKIDOT_STRIPPED_FFFD_SENTINEL
                ) || wikidot_literal_typography_from_sentinel(ch).is_some()
            }) {
                for ch in text.chars() {
                    match ch {
                        WIKIDOT_LEFT_GUILLEMET_SENTINEL => ctx.push_str("«"),
                        WIKIDOT_RIGHT_GUILLEMET_SENTINEL => ctx.push_str("»"),
                        WIKIDOT_TYPOGRAPHY_NBSP_SENTINEL => ctx.push('\u{a0}'),
                        WIKIDOT_STRIPPED_FFFD_SENTINEL => {}
                        _ => ctx.push(
                            wikidot_literal_typography_from_sentinel(ch).unwrap_or(ch),
                        ),
                    }
                }
            } else {
                ctx.push_str(text);
            }
        }
        Element::Email(email) => {
            // Table-of-contents entries show the rendered heading text, so
            // an email reads as its obfuscated form, matching live Wikidot.
            if ctx.title_mode() && ctx.settings().layout.legacy() {
                ctx.push_str(&wikidot_obfuscated_email(email));
            } else {
                ctx.push_str(email);
            }
        }
        Element::EmailDescribed {
            email,
            label,
            details,
        } => {
            if ctx.title_mode() && ctx.settings().layout.legacy() {
                match details.claimed_placeholder {
                    Some(index) => {
                        ctx.push_str(&wikidot_obfuscated_email_claimed(
                            email,
                            usize::try_from(index)
                                .expect("claimed placeholder index fits in usize"),
                        ));
                    }
                    None if email.contains('@') => {
                        ctx.push_str(&wikidot_obfuscated_email_described(
                            email,
                            label,
                            &details.newline_placeholders,
                        ));
                    }
                    None => ctx.push_str(label),
                }
            } else {
                ctx.push_str(label);
            }
        }
        Element::Delayed(delayed) => {
            if !delayed.is_invisible_boundary() {
                panic!("unbound delayed element reached the text renderer")
            }
        }
        Element::ContentSeparator => {}
        Element::Variable(name) => {
            let value = match ctx.variables().get(name) {
                Some(value) => str!(value),
                None => format!("{{${name}}}"),
            };

            debug!(
                "Rendering variable (name '{}', value {})",
                name.as_ref(),
                value,
            );
            ctx.push_str(&value);
        }
        Element::Table(table) => {
            if !ctx.ends_with_newline() {
                ctx.add_newline();
            }

            for row in &table.rows {
                for cell in &row.cells {
                    render_elements(ctx, &cell.elements);
                }

                ctx.add_newline();
            }

            ctx.add_newline();
        }
        Element::TabView(items) => {
            for item in items {
                match item {
                    TabViewItem::Tab(tab) | TabViewItem::Remote(tab) => {
                        ctx.push_str(&tab.label);
                        ctx.add_newline();

                        render_elements(ctx, &tab.elements);
                        ctx.add_newline();
                    }
                    TabViewItem::Content(elements) => {
                        render_elements(ctx, elements);
                        ctx.add_newline();
                    }
                }
            }
        }
        Element::StandaloneButton(button) => ctx.push_str(&button.label),
        Element::SocialButtons(_) => {}
        Element::EmbedVideo(_) => {}
        Element::Gallery(_) => {}
        Element::Anchor { elements, .. } => render_elements(ctx, elements),
        Element::AnchorName(_) => {}
        Element::Link { link, label, .. } => {
            let site = ctx.info().site.as_ref();

            ctx.handle().get_link_label(site, link, label, |label| {
                ctx.push_str(label);
            });
        }
        Element::FileLink { label, .. } => ctx.push_str(label),
        Element::Image { .. } => {}
        Element::Audio { .. } => {}
        Element::Video { .. } => {}
        Element::List { items, .. } => {
            if !ctx.ends_with_newline() {
                ctx.add_newline();
            }

            for item in items.iter() {
                match item {
                    ListItem::SubList { element } => render_element(ctx, element),
                    ListItem::Elements { elements, .. } => {
                        if elements.is_empty() {
                            continue;
                        }

                        render_elements(ctx, elements);
                        if !ctx.ends_with_newline() {
                            ctx.add_newline();
                        }
                    }
                }
            }
        }
        Element::DefinitionList(items) => {
            for DefinitionListItem {
                key_elements,
                value_elements,
                ..
            } in items
            {
                render_elements(ctx, key_elements);
                ctx.push(' ');
                render_elements(ctx, value_elements);
                ctx.add_newline();
            }

            ctx.add_newline();
        }
        Element::RadioButton { .. } | Element::CheckBox { .. } => {}
        Element::Collapsible(collapsible) => {
            render_elements(ctx, &collapsible.elements);
        }
        Element::WikidotBlockFrame(frame) => {
            ctx.add_newline();
            render_elements(ctx, &frame.children);
            ctx.add_newline();
        }
        Element::TableOfContents { .. } => {}
        Element::Footnote(index) => {
            if ctx.title_mode() {
                if ctx.settings().layout.legacy() {
                    let trimmed =
                        ctx.buffer().trim_end_matches([' ', '\t', '\n', '\r']).len();
                    ctx.buffer().truncate(trimmed);
                }
                ctx.push_str(&index.index.to_string());
            }
        }
        Element::BibliographyCite {
            label, brackets, ..
        } => {
            if ctx.title_mode() && ctx.settings().layout.legacy() {
                if let Some((index, _)) = ctx.get_bibliography_ref(label) {
                    if *brackets {
                        ctx.push('[');
                    }
                    str_write!(ctx, "{index}");
                    if *brackets {
                        ctx.push(']');
                    }
                } else {
                    str_write!(ctx, "Bibliography item {label} not found.");
                }
            }
        }
        Element::FootnoteBlock { .. } | Element::BibliographyBlock { .. } => {}
        Element::User { name, .. } => {
            if ctx.title_mode() && ctx.settings().layout.legacy() {
                render_user_title(ctx, name);
            } else {
                ctx.push_str(name);
            }
        }
        Element::Date { value, format, .. } => {
            let formatted = if ctx.settings().layout.legacy() {
                if ctx.title_mode() {
                    value.format_or_default_wikidot(
                        Some(crate::tree::WIKIDOT_DEFAULT_DATE_FORMAT),
                        "en",
                    )
                } else {
                    value.format_or_default_wikidot(
                        format.as_deref().map(std::borrow::Cow::as_ref),
                        ctx.language(),
                    )
                }
            } else {
                value.format_or_default(
                    format.as_deref().map(std::borrow::Cow::as_ref),
                    ctx.language(),
                )
            };
            ctx.push_str(&formatted);
        }
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            render_elements(ctx, elements)
        }
        Element::Code(code_block) => {
            ctx.add_newline();
            ctx.push_str(&code_block.contents);
            ctx.add_newline();
        }
        Element::Math { .. } => {}
        Element::MathInline { latex_source } => {
            if ctx.title_mode() && ctx.settings().layout.legacy() {
                str_write!(ctx, "${latex_source}$");
            }
        }
        Element::EquationReference(name) => {
            if ctx.title_mode() && ctx.settings().layout.legacy() {
                if let Some(index) = ctx.title_equation_number(name) {
                    str_write!(ctx, "{index}");
                }
            } else {
                str_write!(ctx, "[{name}]");
            }
        }
        Element::Embed(embed) => {
            if matches!(embed.as_ref(), Embed::Candidate(candidate)
                if candidate.fallback == EmbedFallback::ErrorBlock)
            {
                ctx.push_str(EMBED_NO_MATCH_MESSAGE);
            }
        }
        Element::Html { .. } | Element::Iframe { .. } => {}
        Element::Include(include) => {
            debug!(
                "Rendering include (variables length {}, elements length {})",
                include.variables.len(),
                include.elements.len(),
            );

            ctx.variables_mut().push_scope(&include.variables);
            render_elements(ctx, &include.elements);
            ctx.variables_mut().pop_scope();
        }
        Element::Style(_) | Element::ClearFloat(_) => {}
        Element::LineBreak => ctx.add_newline(),
        Element::LineBreaks(amount) => {
            for _ in 0..amount.get() {
                ctx.add_newline();
            }
        }
        Element::HorizontalRule => {}
        Element::Partial(partial) => render_partial(ctx, partial),
    }
}

fn render_user_title(ctx: &mut TextContext, name: &str) {
    if name.eq_ignore_ascii_case("anonymous") {
        ctx.push_str("Anonymous");
    } else if ctx.user_info(name).is_none() {
        let language = ctx.info().language.clone();
        ctx.push_str(ctx.handle().get_message(&language, "user-missing-pre"));
        ctx.push_str(name);
        ctx.push_str(ctx.handle().get_message(&language, "user-missing-post"));
    } else {
        ctx.push_str(name);
    }
}

fn render_partial(ctx: &mut TextContext, partial: &PartialElement) {
    warn!(
        "Encountered partial element during text rendering: {}",
        partial.name()
    );

    match partial {
        PartialElement::WikidotEmptyInlineOwner
        | PartialElement::WikidotEmptyRawSpan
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
        PartialElement::ListItem(ListItem::Elements { elements, .. }) => {
            if elements.is_empty() {
                return;
            }

            if !ctx.ends_with_newline() {
                ctx.add_newline();
            }
            render_elements(ctx, elements);
            ctx.add_newline();
        }
        PartialElement::ListItem(ListItem::SubList { element }) => {
            render_element(ctx, element)
        }
        PartialElement::TableRow(row) => {
            if !ctx.ends_with_newline() {
                ctx.add_newline();
            }
            for cell in &row.cells {
                render_elements(ctx, &cell.elements);
            }
            ctx.add_newline();
        }
        PartialElement::TableCell(cell) => render_elements(ctx, &cell.elements),
        PartialElement::WikidotFoster(elements) => render_elements(ctx, elements),
        PartialElement::WikidotCollapsibleTail(elements) => {
            render_elements(ctx, elements)
        }
        PartialElement::WikidotCollapsibleHeadingEnd => {}
        PartialElement::Tab(tab) => {
            if !ctx.ends_with_newline() {
                ctx.add_newline();
            }
            ctx.push_str(&tab.label);
            ctx.add_newline();
            render_elements(ctx, &tab.elements);
            ctx.add_newline();
        }
        PartialElement::WikidotEquationNumber(index, _) => {
            ctx.push_str(&format!("({index})"));
        }
        PartialElement::RubyText(ruby_text) => {
            ctx.push('(');
            render_elements(ctx, &ruby_text.elements);
            ctx.push(')');
        }
    }
}

#[test]
fn text_render_skips_non_textual_elements_and_expands_include_variables() {
    use super::TextRender;
    use crate::data::{PageInfo, PageRef};
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        Alignment, AttributeMap, Container, ContainerType, IncludeElement, ListType,
        Module, SyntaxTree, VariableMap,
    };

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let mut variables = VariableMap::new();
    variables.insert(cow!("name"), cow!("included"));

    let tree = SyntaxTree {
        elements: vec![
            Element::Text(cow!("start ")),
            Element::Container(Box::new(Container::new(
                ContainerType::Hidden,
                vec![Element::Text(cow!("hidden"))],
                AttributeMap::new(),
            ))),
            Element::Module(Box::new(Module::rate())),
            Element::Include(Box::new(IncludeElement {
                paragraph_safe: true,
                variables,
                location: PageRef::page_only(cow!("component:text")),
                elements: vec![Element::Variable(cow!("name"))],
            })),
            Element::List {
                ltype: ListType::Bullet,
                attributes: AttributeMap::new(),
                wikidot_explicit_block: false,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: false,
                items: Box::new(vec![
                    ListItem::Elements {
                        attributes: AttributeMap::new(),
                        elements: Box::new(vec![]),
                    },
                    ListItem::Elements {
                        attributes: AttributeMap::new(),
                        elements: Box::new(vec![Element::Text(cow!("list item"))]),
                    },
                ]),
            },
            Element::RadioButton {
                name: Box::new(cow!("choice")),
                checked: true,
                attributes: AttributeMap::new(),
            },
            Element::CheckBox {
                checked: true,
                attributes: AttributeMap::new(),
            },
            Element::TableOfContents {
                align: Some(Alignment::Left),
                attributes: AttributeMap::new(),
                wikidot_label_spans: Box::new(Vec::new()),
            },
            Element::Footnote(1.into()),
            Element::FootnoteBlock {
                title: Some(Box::new(cow!("Notes"))),
                hide: false,
                wikidot_wrappers: Box::new(Vec::new()),
                wikidot_inline_suffix: false,
                wikidot_inline_prefix: false,
                wikidot_tail_attached: false,
                wikidot_head_attached: false,
            },
            Element::BibliographyCite {
                label: Box::new(cow!("ref")),
                brackets: true,
                inline: false,
            },
            Element::BibliographyBlock {
                index: 0,
                title: Some(Box::new(cow!("References"))),
                hide: false,
            },
        ],
        ..SyntaxTree::default()
    };

    let output = TextRender.render(&tree, &page_info, &settings);

    assert_eq!(output, "start included\nlist item");
}

#[test]
fn text_render_ignores_embedvideo_elements() {
    use super::TextRender;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{Element, SourceSha256, SyntaxTree};

    let embed = serde_json::from_value(serde_json::json!({
        "source": "[[embedvideo]]x[[/embedvideo]]",
        "payload": "x",
        "source-sha256": SourceSha256::digest("[[embedvideo]]x[[/embedvideo]]").to_hex(),
    }))
    .unwrap();
    let tree = SyntaxTree {
        elements: vec![Element::EmbedVideo(embed)],
        ..SyntaxTree::default()
    };
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    assert_eq!(TextRender.render(&tree, &page_info, &settings), "");
}

#[test]
fn text_render_tolerates_partial_elements() {
    use super::TextRender;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{AttributeMap, PartialElement, SyntaxTree};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let tree = SyntaxTree {
        elements: vec![
            Element::Partial(PartialElement::ListItem(ListItem::Elements {
                attributes: AttributeMap::new(),
                elements: Box::new(vec![Element::Text(cow!("partial"))]),
            })),
            Element::Text(cow!("after")),
        ],
        ..SyntaxTree::default()
    };

    assert_eq!(
        TextRender.render(&tree, &page_info, &settings),
        "partial\nafter",
    );
}

#[cfg(test)]
mod targeted_text_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::delayed::DelayedElement;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::text::{TextRender, TitleRefs};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        Bibliography, BibliographyList, HostFragment, PartialElement, SyntaxTree,
    };
    use std::collections::HashMap;
    use std::num::NonZeroUsize;

    #[test]
    fn text_title_emails_bibliography_and_equation_number_partials() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let elements = vec![
            Element::EmailDescribed {
                email: Box::new(cow!("a@example.com")),
                label: Box::new(cow!("a")),
                details: crate::tree::EmailDescriptionDetails::new(Some(1), Vec::new()),
            },
            Element::EmailDescribed {
                email: Box::new(cow!("plain")),
                label: Box::new(cow!("plain-label")),
                details: crate::tree::EmailDescriptionDetails::empty(),
            },
            Element::BibliographyCite {
                label: Box::new(cow!("alpha")),
                brackets: true,
                inline: false,
            },
            Element::Partial(PartialElement::WikidotEquationNumber(
                NonZeroUsize::new(3).unwrap(),
                Box::new(Vec::new()),
            )),
        ];
        let mut bibliography = Bibliography::new();
        bibliography.add(cow!("alpha"), vec![Element::Text(cow!("entry"))]);
        let mut bibliographies = BibliographyList::new();
        bibliographies.push(bibliography);
        let equations = HashMap::new();
        let refs = TitleRefs {
            equation_numbers: &equations,
            bibliographies: &bibliographies,
        };
        let title = TextRender.render_partial_title_with_refs(
            &elements,
            &info,
            &settings,
            0,
            &crate::render::Handle,
            refs,
        );
        assert!(title.contains("[1]"), "{title}");
        let plain = TextRender.render_partial(&elements, &info, &settings, 0);
        assert!(plain.contains("(3)"), "{plain}");
    }

    #[test]
    #[should_panic(expected = "unbound delayed element reached the text renderer")]
    fn unbound_delayed_element_panics_in_text() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tree = SyntaxTree {
            elements: vec![Element::Delayed(DelayedElement::runtime_text("x"))],
            ..SyntaxTree::default()
        };
        let _ = TextRender.render(&tree, &info, &settings);
    }

    #[test]
    fn host_fragments_keep_authored_source_in_text_rendering() {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tree = SyntaxTree {
            elements: vec![
                HostFragment::block("widget", "[[widget]]")
                    .with_body("<raw>")
                    .with_closing_source("[[/widget]]")
                    .into_element(),
                HostFragment::block("figure", "[[figure]]")
                    .with_body("not rendered twice")
                    .with_children(vec![Element::Text(cow!("child"))])
                    .with_closing_source("[[/figure]]")
                    .into_element(),
                HostFragment::inline("button", "[[button]]")
                    .without_body()
                    .into_element(),
                Element::Module(Box::new(Module::Runtime {
                    name: cow!("ordinary"),
                    arguments: Vec::new(),
                    body: cow!(""),
                })),
            ],
            ..SyntaxTree::default()
        };

        assert_eq!(
            TextRender.render(&tree, &info, &settings),
            "[[widget]]<raw>[[/widget]][[figure]]child[[/figure]][[button]]",
        );

        let legacy_settings =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let legacy_tree = SyntaxTree {
            elements: vec![
                Element::Module(Box::new(Module::Runtime {
                    name: cow!("ordinary"),
                    arguments: Vec::new(),
                    body: cow!(""),
                })),
                Element::Module(Box::new(Module::Runtime {
                    name: cow!("Pages"),
                    arguments: Vec::new(),
                    body: cow!(""),
                })),
            ],
            ..SyntaxTree::default()
        };
        assert!(
            TextRender
                .render(&legacy_tree, &info, &legacy_settings)
                .contains("[[module ordinary]] No such module")
        );
    }
}
