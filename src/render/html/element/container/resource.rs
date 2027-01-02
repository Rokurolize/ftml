/*
 * render/html/element/container/resource.rs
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

use super::super::embed::{
    EmbedOutput, resolve_embed_candidate, resolve_serialized_iframe,
};
use super::super::iframe::resolve_iframe_output;
use super::super::link::render_anchor_with;
use super::super::prelude::*;
use super::{
    color_drops_final_break, container_trailing_break_drops_newline, render_color_with,
    render_container_with, render_contents_dropping_final_break_newline,
    wikidot_iframe_break_tail, wikidot_inline_container_folds_html,
};
use crate::tree::{
    AnchorTarget, AttributeMap, ColorElement, Container, ContainerType,
    EMBED_NO_MATCH_MESSAGE, Embed, EmbedErrorSpacing, EmbedFallback,
};
use std::ops::Range;

enum InlineWrapper<'a> {
    Container(&'a Container<'a>),
    Anchor(&'a AttributeMap<'a>, Option<AnchorTarget>),
    Color(&'a ColorElement<'a>),
}

enum PlannedResource<'a> {
    Leaf(EmbedOutput<'a>),
    Wrapper(InlineWrapper<'a>, InlineResources<'a>),
}

impl PlannedResource<'_> {
    fn suppressed(&self) -> bool {
        crate::work::record_work(1);
        match self {
            Self::Leaf(output) => matches!(output, EmbedOutput::Empty),
            Self::Wrapper(_, children) => children.suppressed(),
        }
    }

    fn breaks_paragraph(&self) -> bool {
        crate::work::record_work(1);
        match self {
            Self::Leaf(output) => matches!(output, EmbedOutput::Error),
            Self::Wrapper(InlineWrapper::Container(_), children) => {
                children.breaks_paragraph
            }
            Self::Wrapper(_, _) => false,
        }
    }

    fn render(&self, ctx: &mut HtmlContext) {
        if self.suppressed() {
            return;
        }

        match self {
            Self::Leaf(output) => output.render(ctx, true),
            Self::Wrapper(wrapper, children) => match wrapper {
                InlineWrapper::Container(container) => {
                    render_container_with(
                        ctx,
                        container,
                        Some(&mut |ctx| {
                            let drop_break = ctx.layout().legacy()
                                && container_trailing_break_drops_newline(
                                    container.ctype(),
                                );
                            children.render_all(ctx, drop_break);
                        }),
                    );
                }
                InlineWrapper::Anchor(attributes, target) => {
                    render_anchor_with(ctx, children, attributes, *target);
                }
                InlineWrapper::Color(color) => {
                    render_color_with(ctx, &color.color, color.background, |ctx| {
                        children.render_all(
                            ctx,
                            color_drops_final_break(ctx, children.elements),
                        );
                    });
                }
            },
        }
    }
}

pub(in crate::render::html::element) struct InlineResources<'a> {
    pub(in crate::render::html::element) elements: &'a [Element<'a>],
    plans: Vec<(usize, PlannedResource<'a>)>,
    suppressed: bool,
    breaks_paragraph: bool,
}

impl<'a> InlineResources<'a> {
    pub(in crate::render::html::element) fn plan(
        ctx: &HtmlContext,
        elements: &'a [Element<'a>],
    ) -> Self {
        if ctx.skip_inline_resource_planning() {
            return Self {
                elements,
                plans: Vec::new(),
                suppressed: false,
                breaks_paragraph: false,
            };
        }
        let plans: Vec<_> = elements
            .iter()
            .enumerate()
            .filter_map(|(index, element)| {
                plan_resource(ctx, element).map(|plan| (index, plan))
            })
            .collect();
        let suppressed = plans.len() == elements.len()
            && !plans.is_empty()
            && plans.iter().all(|(_, plan)| plan.suppressed());
        let breaks_paragraph = elements.len() == 1
            && plans
                .first()
                .is_some_and(|(_, plan)| plan.breaks_paragraph());
        Self {
            elements,
            plans,
            suppressed,
            breaks_paragraph,
        }
    }

    pub(in crate::render::html::element) fn suppressed(&self) -> bool {
        self.suppressed
    }

    pub(in crate::render::html::element) fn render_all(
        &self,
        ctx: &mut HtmlContext,
        drop_break: bool,
    ) {
        self.render(ctx, 0..self.elements.len(), drop_break);
    }

    pub(in crate::render::html::element) fn render(
        &self,
        ctx: &mut HtmlContext,
        range: Range<usize>,
        drop_break: bool,
    ) {
        let start = self
            .plans
            .partition_point(|(index, _)| *index < range.start);
        let end =
            self.plans[start..].partition_point(|(index, _)| *index < range.end) + start;
        render_planned_contents(
            ctx,
            self.elements,
            range,
            &self.plans[start..end],
            drop_break,
        );
    }
}

fn is_inline_wrapper(ctype: ContainerType) -> bool {
    matches!(
        ctype,
        ContainerType::Bold
            | ContainerType::Italics
            | ContainerType::Underline
            | ContainerType::Superscript
            | ContainerType::Subscript
            | ContainerType::Strikethrough
            | ContainerType::Monospace
            | ContainerType::Span
            | ContainerType::Size
            | ContainerType::Mark
            | ContainerType::Insertion
            | ContainerType::Deletion
    )
}

fn unwrap_inline<'a>(
    mut leaf: &'a Element<'a>,
) -> (&'a Element<'a>, Vec<&'a Container<'a>>) {
    let mut wrappers = Vec::new();
    while let Element::Container(wrapper) = leaf
        && is_inline_wrapper(wrapper.ctype())
        && let [child] = wrapper.elements()
    {
        wrappers.push(wrapper.as_ref());
        leaf = child;
    }
    (leaf, wrappers)
}

fn render_wrappers(
    ctx: &mut HtmlContext,
    wrappers: &[&Container],
    render: &mut dyn FnMut(&mut HtmlContext),
) {
    if let Some((wrapper, rest)) = wrappers.split_first() {
        render_container_with(
            ctx,
            wrapper,
            Some(&mut |ctx| {
                render_wrappers(ctx, rest, render);
            }),
        );
    } else {
        render(ctx);
    }
}

pub(in crate::render::html::element) struct EmbedErrorBlock<'a> {
    container: &'a Container<'a>,
    wrappers: Vec<&'a Container<'a>>,
    output: EmbedOutput<'a>,
    pub spacing: EmbedErrorSpacing,
    pub multiline: bool,
}

impl EmbedErrorBlock<'_> {
    pub fn suppressed(&self) -> bool {
        matches!(self.output, EmbedOutput::Empty)
    }

    pub fn render(&self, ctx: &mut HtmlContext) {
        match &self.output {
            EmbedOutput::Error => render_container_with(
                ctx,
                self.container,
                Some(&mut |ctx| {
                    render_wrappers(ctx, &self.wrappers, &mut |ctx| {
                        ctx.push_escaped_text(EMBED_NO_MATCH_MESSAGE);
                    });
                }),
            ),
            EmbedOutput::Empty => {}
            output => {
                render_wrappers(ctx, &self.wrappers, &mut |ctx| output.render(ctx, false))
            }
        }
    }
}

pub(in crate::render::html::element) fn plan_embed_error_container<'a>(
    ctx: &HtmlContext,
    container: &'a Container<'a>,
) -> Option<EmbedErrorBlock<'a>> {
    if container.ctype() != ContainerType::Div
        || !container
            .attributes()
            .get()
            .get("class")
            .is_some_and(|class| class == "error-block")
    {
        return None;
    }
    let [element] = container.elements() else {
        return None;
    };
    let (leaf, wrappers) = unwrap_inline(element);
    let Element::Embed(embed) = leaf else {
        return None;
    };
    let Embed::Candidate(candidate) = embed.as_ref() else {
        return None;
    };
    (candidate.fallback == EmbedFallback::ErrorBlock).then(|| EmbedErrorBlock {
        container,
        wrappers,
        output: resolve_embed_candidate(ctx, candidate),
        spacing: candidate.error_spacing,
        multiline: candidate.source.contains(['\n', '\r']),
    })
}

fn plan_resource<'a>(
    ctx: &HtmlContext,
    element: &'a Element<'a>,
) -> Option<PlannedResource<'a>> {
    crate::work::record_work(1);
    let output = match element {
        Element::Iframe {
            url,
            attributes,
            source,
        } => resolve_iframe_output(
            ctx,
            super::super::iframe::iframe_resource(url, source.as_deref(), attributes),
        ),
        Element::Embed(embed) => match embed.as_ref() {
            Embed::Candidate(candidate) => resolve_embed_candidate(ctx, candidate),
            Embed::Iframe { url, html } => resolve_serialized_iframe(ctx, url, html),
            _ => return None,
        },
        _ => {
            let (wrapper, elements) = match element {
                Element::Container(container) if can_plan_inline(ctx, container) => {
                    (InlineWrapper::Container(container), container.elements())
                }
                Element::Anchor {
                    attributes,
                    target,
                    elements,
                } => (
                    InlineWrapper::Anchor(attributes, *target),
                    elements.as_slice(),
                ),
                Element::Color(color) => {
                    (InlineWrapper::Color(color), color.elements.as_slice())
                }
                _ => return None,
            };
            let children = InlineResources::plan(ctx, elements);
            return (!children.plans.is_empty())
                .then_some(PlannedResource::Wrapper(wrapper, children));
        }
    };
    Some(PlannedResource::Leaf(output))
}

fn can_plan_inline(ctx: &HtmlContext, container: &Container) -> bool {
    is_inline_wrapper(container.ctype())
        && !(ctx.layout().legacy()
            && (wikidot_inline_container_folds_html(container)
                || matches!(
                    container.ctype(),
                    ContainerType::Span | ContainerType::Size
                ) && wikidot_iframe_break_tail(container.elements()).is_some()))
}

pub(in crate::render::html::element) fn continues_inline_resource_scope(
    ctx: &HtmlContext,
    element: &Element,
) -> bool {
    match element {
        Element::Anchor { .. } | Element::Color(_) => true,
        Element::Container(container) => can_plan_inline(ctx, container),
        _ => false,
    }
}

pub(super) fn render_resource_container(
    ctx: &mut HtmlContext,
    container: &Container,
) -> bool {
    if ctx.skip_inline_resource_planning() {
        return false;
    }
    let paragraph = container.ctype() == ContainerType::Paragraph;
    if !paragraph && !can_plan_inline(ctx, container) {
        return false;
    }

    let InlineResources {
        elements, plans, ..
    } = InlineResources::plan(ctx, container.elements());
    if plans.is_empty() {
        ctx.with_inline_resource_planning_skipped(true, |ctx| {
            super::render_container_internal(ctx, container);
        });
        return true;
    }

    let mut start = 0;
    let mut first_plan = 0;
    if paragraph {
        for (position, (index, plan)) in plans.iter().enumerate() {
            if !plan.breaks_paragraph() {
                continue;
            }
            render_run(
                ctx,
                container,
                start..*index,
                &plans[first_plan..position],
                start != 0,
                true,
            );
            EmbedOutput::Error.render(ctx, false);
            start = index + 1;
            first_plan = position + 1;
        }
    }
    render_run(
        ctx,
        container,
        start..elements.len(),
        &plans[first_plan..],
        start != 0,
        false,
    );
    true
}

fn render_planned_contents(
    ctx: &mut HtmlContext,
    elements: &[Element],
    range: Range<usize>,
    plans: &[(usize, PlannedResource)],
    drop_break: bool,
) {
    let mut start = range.start;
    for (index, plan) in plans {
        ctx.with_inline_resource_planning_skipped(true, |ctx| {
            render_elements(ctx, &elements[start..*index]);
        });
        plan.render(ctx);
        start = index + 1;
    }
    ctx.with_inline_resource_planning_skipped(true, |ctx| {
        if drop_break {
            render_contents_dropping_final_break_newline(
                ctx,
                &elements[start..range.end],
            );
        } else {
            render_elements(ctx, &elements[start..range.end]);
        }
    });
}

fn render_run(
    ctx: &mut HtmlContext,
    container: &Container,
    range: Range<usize>,
    plans: &[(usize, PlannedResource)],
    after_error: bool,
    before_error: bool,
) {
    if plans.len() == range.len() && plans.iter().all(|(_, plan)| plan.suppressed()) {
        return;
    }

    let legacy = ctx.layout().legacy();
    let bare = legacy && after_error;
    let render = &mut |ctx: &mut HtmlContext| {
        let output_start = ctx.buffer().len();
        render_planned_contents(
            ctx,
            container.elements(),
            range.clone(),
            plans,
            legacy && !bare,
        );
        if bare {
            let body = ctx.buffer();
            let run = &body[output_start..];
            let suffix = run.trim_start_matches([' ', '\t']);
            let trim = run.len() - suffix.len();
            let needs_newline = !suffix.is_empty()
                && !suffix.starts_with("<br />\n")
                && !suffix.starts_with('\n');
            body.drain(output_start..output_start + trim);
            if needs_newline {
                body.insert(output_start, '\n');
            }
        }
        if legacy && before_error {
            let body = ctx.buffer();
            let end =
                output_start + body[output_start..].trim_end_matches([' ', '\t']).len();
            body.truncate(end);
        }
    };
    if bare {
        render(ctx);
    } else {
        render_container_with(ctx, container, Some(render));
    }
    if legacy && before_error && !ctx.buffer().ends_with('\n') {
        ctx.push_raw('\n');
    }
}
