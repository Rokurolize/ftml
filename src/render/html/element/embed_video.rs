/*
 * render/html/element/embed_video.rs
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
use crate::tree::EmbedVideo;

pub fn render_embed_video(ctx: &mut HtmlContext, embed_video: &EmbedVideo<'_>) {
    let outcome = ctx.resource_policy().resolve_embed_video(
        embed_video,
        ctx.info(),
        ctx.settings(),
    );
    if super::embed::render_embed_override(ctx, outcome) {
        return;
    }
    let id = ctx.random().generate_embed_video_id();
    ctx.require_embed_video(id.clone(), embed_video);

    let mut marker = ctx.html().div();
    marker.attr(attr!(
        "class" => "wj-embed-video",
        "id" => &id,
    ));
}

#[cfg(test)]
mod targeted_render_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{Element, SourceSha256, SyntaxTree};

    #[test]
    fn embed_video_renders_marker_and_records_requirement() {
        crate::test::logging::enable_trace_logging();
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let source = "[[embedvideo]]payload[[/embedvideo]]";
        let embed_video: EmbedVideo<'static> =
            serde_json::from_value(serde_json::json!({
                "source": source,
                "payload": "payload",
                "source-sha256": SourceSha256::digest(source).to_hex(),
            }))
            .unwrap();
        let tree = SyntaxTree {
            elements: vec![Element::EmbedVideo(Box::new(embed_video))],
            ..SyntaxTree::default()
        };
        let output = HtmlRender.render(&tree, &page_info, &settings);
        assert!(output.body.contains("wj-embed-video"), "{}", output.body);
        let requirement = output
            .resource_requirements
            .iter()
            .find_map(|requirement| requirement.embed_video_requirement())
            .expect("embed video requirement");
        assert_eq!(requirement.embed_video().payload(), "payload");
        assert!(output.body.contains(requirement.id()));
    }
}
