/*
 * render/html/element/module.rs
 *
 * ftml - Library to parse Wikidot text
 * Copyright (C) 2019-2026 Wikijump Team
 *
 * This program is free software: you can redistribute it and/or modify
 * it under the terms of the GNU Affero General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 */

use super::prelude::*;
use crate::render::ModuleRenderOutcome;
use crate::tree::Module;

pub fn render_module(ctx: &mut HtmlContext, module: &Module<'_>) {
    let outcome = ctx.with_module_render_context(module, |handle, module_ctx| {
        handle.render_module(module, module_ctx)
    });
    match outcome {
        ModuleRenderOutcome::Html(html) => ctx.push_raw_str(&html),
        ModuleRenderOutcome::Empty => {}
        ModuleRenderOutcome::Unhandled => match (ctx.layout(), module) {
            (Layout::Wikidot, Module::Runtime { name, .. })
                if !Module::is_wikidot_standard_runtime_name(name) =>
            {
                ctx.html()
                    .div()
                    .attr(attr!("class" => "error-block"))
                    .inner(|ctx| {
                        ctx.push_escaped_text("[[module ");
                        ctx.html().em().contents(name);
                        ctx.push_escaped_text("]] No such module, please ");
                        ctx.html()
                            .a()
                            .attr(attr!(
                                "href" => "https://www.wikidot.com/doc:modules",
                                "target" => "_blank",
                            ))
                            .contents("check available modules");
                        ctx.push_escaped_text(" and fix this page.");
                    });
            }
            _ => ctx.handle().render_module(ctx.buffer(), module),
        },
    }
}
