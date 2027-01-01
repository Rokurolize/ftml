/*
 * render/html/element/embed.rs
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
use crate::parsing::{WikidotEmbedBody, wikidot_embed_body};
use crate::render::EmbedPolicyOutcome;
use crate::tree::{Embed, EmbedCandidate, EmbedFallback};

pub(super) enum LegacyEmbedOutput {
    Html(String),
    Empty,
    Error,
}

impl LegacyEmbedOutput {
    pub(super) fn render(self, ctx: &mut HtmlContext, inline: bool) {
        match self {
            Self::Html(html) => ctx.push_raw_str(&html),
            Self::Empty => {}
            Self::Error if inline => ctx.push_raw_str(
                r#"<span class="error-inline">Sorry, no match for the embedded content.</span>"#,
            ),
            Self::Error => ctx.push_raw_str(
                r#"<div class="error-block">Sorry, no match for the embedded content.</div>"#,
            ),
        }
    }
}

pub(super) fn resolve_legacy_embed(
    ctx: &HtmlContext,
    candidate: &EmbedCandidate<'_>,
) -> LegacyEmbedOutput {
    let policy = ctx.resource_policy();
    let mut outcome =
        policy.resolve_embed_candidate(candidate, ctx.info(), ctx.settings());
    let fallback = wikidot_embed_body(&candidate.body);
    if outcome == EmbedPolicyOutcome::Default
        && let WikidotEmbedBody::Iframe(embed) = &fallback
    {
        outcome = policy.resolve_embed(embed, ctx.info(), ctx.settings());
    }
    match outcome {
        EmbedPolicyOutcome::AllowHtml(html) => LegacyEmbedOutput::Html(html),
        EmbedPolicyOutcome::NoMatch => LegacyEmbedOutput::Error,
        EmbedPolicyOutcome::Suppress => LegacyEmbedOutput::Empty,
        EmbedPolicyOutcome::Default => match fallback {
            WikidotEmbedBody::Iframe(Embed::Iframe { html, .. }) => {
                LegacyEmbedOutput::Html(html.into_owned())
            }
            WikidotEmbedBody::Iframe(_) => LegacyEmbedOutput::Empty,
            WikidotEmbedBody::Suppressed => LegacyEmbedOutput::Empty,
            WikidotEmbedBody::NoMatch => LegacyEmbedOutput::Error,
        },
    }
}

pub(super) fn render_embed_override(
    ctx: &mut HtmlContext,
    outcome: EmbedPolicyOutcome,
) -> bool {
    let output = match outcome {
        EmbedPolicyOutcome::Default => return false,
        EmbedPolicyOutcome::AllowHtml(html) => LegacyEmbedOutput::Html(html),
        EmbedPolicyOutcome::NoMatch => LegacyEmbedOutput::Error,
        EmbedPolicyOutcome::Suppress => LegacyEmbedOutput::Empty,
    };
    output.render(ctx, false);
    true
}

pub fn render_embed(ctx: &mut HtmlContext, embed: &Embed) {
    if let Embed::Candidate(candidate) = embed {
        let output = resolve_legacy_embed(ctx, candidate);
        if candidate.fallback == EmbedFallback::ErrorBlock
            && matches!(output, LegacyEmbedOutput::Error)
        {
            ctx.push_escaped_text("Sorry, no match for the embedded content.");
        } else {
            let inline = matches!(
                candidate.fallback,
                EmbedFallback::Iframe | EmbedFallback::SuppressedInline
            );
            output.render(ctx, inline);
        }
        return;
    }

    let outcome = ctx
        .resource_policy()
        .resolve_embed(embed, ctx.info(), ctx.settings());
    if render_embed_override(ctx, outcome) {
        return;
    }

    if let Embed::Iframe { url, html } = embed {
        if !crate::url::is_script_url(url)
            && let WikidotEmbedBody::Iframe(Embed::Iframe { html, .. }) =
                wikidot_embed_body(html)
        {
            ctx.push_raw_str(&html);
        }
        return;
    }

    ctx.html()
        .div()
        .attr(attr!(
            "class" => "wj-embed",
        ))
        .inner(|ctx| match embed {
            Embed::Youtube { video_id } => {
                let url = format!("https://www.youtube.com/embed/{video_id}");

                ctx.html().iframe().attr(attr!(
                    "src" => &url,
                    "frameborder" => "0",
                    "allow" => "accelerometer; autoplay; "
                               "clipboard-write; encrypted-media; "
                               "gyroscope; picture-in-picture",
                    "allowfullscreen",
                ));
            }

            Embed::Vimeo { video_id } => {
                let url = format!("https://player.vimeo.com/video/{video_id}");

                ctx.html().iframe().attr(attr!(
                    "src" => &url,
                    "frameborder" => "0",
                    "allow" => "autoplay; fullscreen; picture-in-picture",
                    "allowfullscreen",
                ));
            }

            Embed::GithubGist { username, hash } => {
                let url = format!("https://gist.github.com/{username}/{hash}.js");

                ctx.html().script().attr(attr!("src" => &url));
            }

            Embed::GitlabSnippet { snippet_id } => {
                let url = format!("https://gitlab.com/-/snippets/{snippet_id}.js");

                ctx.html().script().attr(attr!("src" => &url));
            }
            _ => unreachable!(),
        });
}

#[test]
fn embed_renders_script_variants() {
    crate::test::logging::enable_trace_logging();
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{Element, SyntaxTree};

    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let tree = SyntaxTree {
        elements: vec![
            Element::Embed(Box::new(Embed::GithubGist {
                username: cow!("octocat"),
                hash: cow!("abc123"),
            })),
            Element::Embed(Box::new(Embed::GitlabSnippet {
                snippet_id: cow!("98765"),
            })),
        ],
        ..SyntaxTree::default()
    };

    let output = HtmlRender.render(&tree, &page_info, &settings);

    let expected = concat!(
        r#"<div class="wj-embed"><script src="https://gist.github.com/octocat/abc123.js"></script></div>"#,
        r#"<div class="wj-embed"><script src="https://gitlab.com/-/snippets/98765.js"></script></div>"#,
    );

    assert_eq!(output.body, expected);
}
