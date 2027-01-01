/*
 * render/html/element/social.rs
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
use crate::tree::SocialButtons;

pub fn render_social_buttons(ctx: &mut HtmlContext, social: &SocialButtons) {
    let index = ctx.next_social_index();
    let id = format!("wj-social-{index:032x}");
    let context = crate::render::SocialRenderContext { index, id: &id };
    if let Some(html) = ctx.resource_policy().render_social_with_context(
        social,
        context,
        ctx.info(),
        ctx.settings(),
    ) {
        ctx.push_raw_str(&html);
        return;
    }
    ctx.require_social(id.clone(), social);

    let mut marker = ctx.html().span();
    marker.attr(attr!(
        "class" => "wj-social",
        "id" => &id,
    ));
}
