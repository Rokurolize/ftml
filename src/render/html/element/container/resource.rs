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
use super::super::prelude::*;
use super::{
    render_container_with, render_contents_dropping_final_break_newline,
    wikidot_iframe_break_tail, wikidot_inline_container_folds_html,
};
use crate::tree::{
    Container, ContainerType, EMBED_NO_MATCH_MESSAGE, Embed, EmbedFallback,
};

struct PlannedResource<'a> {
    wrappers: Vec<&'a Container<'a>>,
    output: EmbedOutput<'a>,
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

pub(super) fn render_embed_error_container(
    ctx: &mut HtmlContext,
    container: &Container,
) -> bool {
    if container.ctype() != ContainerType::Div
        || !container
            .attributes()
            .get()
            .get("class")
            .is_some_and(|class| class == "error-block")
    {
        return false;
    }
    let [element] = container.elements() else {
        return false;
    };
    let (leaf, wrappers) = unwrap_inline(element);
    let Element::Embed(embed) = leaf else {
        return false;
    };
    let Embed::Candidate(candidate) = embed.as_ref() else {
        return false;
    };
    if candidate.fallback != EmbedFallback::ErrorBlock {
        return false;
    }
    match resolve_embed_candidate(ctx, candidate) {
        EmbedOutput::Error => render_container_with(
            ctx,
            container,
            Some(&mut |ctx| {
                render_wrappers(ctx, &wrappers, &mut |ctx| {
                    ctx.push_escaped_text(EMBED_NO_MATCH_MESSAGE);
                });
            }),
        ),
        EmbedOutput::Empty => {}
        output => render_wrappers(ctx, &wrappers, &mut |ctx| output.render(ctx, false)),
    }
    true
}

fn plan_resource<'a>(
    ctx: &HtmlContext,
    element: &'a Element<'a>,
    paragraph: bool,
) -> Option<PlannedResource<'a>> {
    let (leaf, wrappers) = if paragraph {
        unwrap_inline(element)
    } else {
        (element, Vec::new())
    };
    let output = match leaf {
        Element::Iframe { .. } => resolve_iframe_output(ctx, leaf),
        Element::Embed(embed) => match embed.as_ref() {
            Embed::Candidate(candidate) => resolve_embed_candidate(ctx, candidate),
            Embed::Iframe { url, html } => resolve_serialized_iframe(ctx, url, html),
            _ => return None,
        },
        _ => return None,
    };
    Some(PlannedResource { wrappers, output })
}

pub(super) fn render_resource_container(
    ctx: &mut HtmlContext,
    container: &Container,
) -> bool {
    let paragraph = container.ctype() == ContainerType::Paragraph;
    if !paragraph
        && (!is_inline_wrapper(container.ctype())
            || (ctx.layout().legacy()
                && (wikidot_inline_container_folds_html(container)
                    || matches!(
                        container.ctype(),
                        ContainerType::Span | ContainerType::Size
                    ) && wikidot_iframe_break_tail(container.elements()).is_some())))
    {
        return false;
    }

    let elements = container.elements();
    let plans: Vec<_> = elements
        .iter()
        .enumerate()
        .filter_map(|(index, element)| {
            plan_resource(ctx, element, paragraph).map(|plan| (index, plan))
        })
        .collect();
    if plans.is_empty() {
        return false;
    }

    if paragraph {
        let mut start = 0;
        let mut first_plan = 0;
        for (position, (index, plan)) in plans.iter().enumerate() {
            if !matches!(plan.output, EmbedOutput::Error) {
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
            plan.output.render(ctx, false);
            start = index + 1;
            first_plan = position + 1;
        }
        render_run(
            ctx,
            container,
            start..elements.len(),
            &plans[first_plan..],
            start != 0,
            false,
        );
    } else {
        render_run(ctx, container, 0..elements.len(), &plans, false, false);
    }
    true
}

fn render_run(
    ctx: &mut HtmlContext,
    container: &Container,
    range: std::ops::Range<usize>,
    plans: &[(usize, PlannedResource)],
    after_error: bool,
    before_error: bool,
) {
    if plans.len() == range.len()
        && plans
            .iter()
            .all(|(_, plan)| matches!(plan.output, EmbedOutput::Empty))
    {
        return;
    }

    let legacy = ctx.layout().legacy();
    let bare = legacy && after_error;
    let render = &mut |ctx: &mut HtmlContext| {
        let output_start = ctx.buffer().len();
        let mut start = range.start;
        for (index, plan) in plans {
            render_elements(ctx, &container.elements()[start..*index]);
            if !matches!(plan.output, EmbedOutput::Empty) {
                render_wrappers(ctx, &plan.wrappers, &mut |ctx| {
                    plan.output.render(ctx, true)
                });
            }
            start = index + 1;
        }
        if legacy && !bare {
            render_contents_dropping_final_break_newline(
                ctx,
                &container.elements()[start..range.end],
            );
        } else {
            render_elements(ctx, &container.elements()[start..range.end]);
        }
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
