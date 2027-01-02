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

pub(super) mod layout;

use super::prelude::*;
use crate::parsing::{WikidotEmbedBody, wikidot_embed_body};
use crate::render::{EmbedPolicyOutcome, IframeResource};
use crate::tree::{EMBED_NO_MATCH_MESSAGE, Embed, EmbedCandidate, EmbedFallback};
use std::borrow::Cow;

pub(super) enum EmbedOutput<'a> {
    Html(String),
    Iframe(IframeResource<'a>),
    Empty,
    Error,
}

impl EmbedOutput<'_> {
    pub(super) fn from_override(outcome: EmbedPolicyOutcome) -> Option<Self> {
        match outcome {
            EmbedPolicyOutcome::Default => None,
            EmbedPolicyOutcome::AllowHtml(html) => Some(Self::Html(html)),
            EmbedPolicyOutcome::NoMatch => Some(Self::Error),
            EmbedPolicyOutcome::Suppress => Some(Self::Empty),
        }
    }

    pub(super) fn render(&self, ctx: &mut HtmlContext, inline: bool) {
        match self {
            Self::Html(html) => ctx.push_raw_str(html),
            Self::Iframe(frame) => super::iframe::write_iframe(ctx, *frame),
            Self::Empty => {}
            Self::Error if inline => {
                ctx.html()
                    .span()
                    .attr(attr!("class" => "error-inline"))
                    .contents(EMBED_NO_MATCH_MESSAGE);
            }
            Self::Error => {
                ctx.html()
                    .div()
                    .attr(attr!("class" => "error-block"))
                    .contents(EMBED_NO_MATCH_MESSAGE);
            }
        }
    }
}

fn resolve_iframe_embed(
    ctx: &HtmlContext,
    url: &str,
    html: String,
    has_srcdoc: bool,
) -> EmbedOutput<'static> {
    let embed = Embed::Iframe {
        url: Cow::Borrowed(url),
        html: Cow::Borrowed(&html),
    };
    let policy = ctx.resource_policy();
    let outcome = policy.resolve_embed(&embed, ctx.info(), ctx.settings());
    match EmbedOutput::from_override(outcome) {
        Some(output) => output,
        None if has_srcdoc && !policy.allow_standalone_embed_srcdoc() => {
            EmbedOutput::Empty
        }
        None => EmbedOutput::Html(html),
    }
}

pub(super) fn resolve_embed_candidate(
    ctx: &HtmlContext,
    candidate: &EmbedCandidate<'_>,
) -> EmbedOutput<'static> {
    let policy = ctx.resource_policy();
    let outcome = policy.resolve_embed_candidate(candidate, ctx.info(), ctx.settings());
    if let Some(output) = EmbedOutput::from_override(outcome) {
        return output;
    }
    match wikidot_embed_body(&candidate.body) {
        WikidotEmbedBody::Iframe {
            url,
            html,
            has_srcdoc,
        } => resolve_iframe_embed(ctx, &url, html, has_srcdoc),
        WikidotEmbedBody::Suppressed => EmbedOutput::Empty,
        WikidotEmbedBody::NoMatch => EmbedOutput::Error,
    }
}

pub(super) fn resolve_serialized_iframe(
    ctx: &HtmlContext,
    url: &str,
    html: &str,
) -> EmbedOutput<'static> {
    let WikidotEmbedBody::Iframe {
        url: parsed_url,
        html,
        has_srcdoc,
    } = wikidot_embed_body(html)
    else {
        return EmbedOutput::Empty;
    };
    if parsed_url != url {
        return EmbedOutput::Empty;
    }
    resolve_iframe_embed(ctx, &parsed_url, html, has_srcdoc)
}

pub(super) fn render_embed_override(
    ctx: &mut HtmlContext,
    outcome: EmbedPolicyOutcome,
) -> bool {
    let Some(output) = EmbedOutput::from_override(outcome) else {
        return false;
    };
    output.render(ctx, false);
    true
}

enum LegacyEmbed<'a> {
    Youtube(&'a str),
    Vimeo(&'a str),
    GithubGist(&'a str, &'a str),
    GitlabSnippet(&'a str),
}

pub fn render_embed(ctx: &mut HtmlContext, embed: &Embed) {
    let legacy = match embed {
        Embed::Candidate(candidate) => {
            let output = resolve_embed_candidate(ctx, candidate);
            match candidate.fallback {
                EmbedFallback::ErrorBlock if matches!(output, EmbedOutput::Error) => {
                    ctx.push_escaped_text(EMBED_NO_MATCH_MESSAGE);
                }
                fallback => output.render(
                    ctx,
                    matches!(
                        fallback,
                        EmbedFallback::Iframe | EmbedFallback::SuppressedInline
                    ),
                ),
            }
            return;
        }
        Embed::Iframe { url, html } => {
            resolve_serialized_iframe(ctx, url, html).render(ctx, false);
            return;
        }
        Embed::Youtube { video_id } => LegacyEmbed::Youtube(video_id),
        Embed::Vimeo { video_id } => LegacyEmbed::Vimeo(video_id),
        Embed::GithubGist { username, hash } => LegacyEmbed::GithubGist(username, hash),
        Embed::GitlabSnippet { snippet_id } => LegacyEmbed::GitlabSnippet(snippet_id),
    };

    let outcome = ctx
        .resource_policy()
        .resolve_embed(embed, ctx.info(), ctx.settings());
    if render_embed_override(ctx, outcome) {
        return;
    }

    ctx.html()
        .div()
        .attr(attr!(
            "class" => "wj-embed",
        ))
        .inner(|ctx| match legacy {
            LegacyEmbed::Youtube(video_id) => {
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

            LegacyEmbed::Vimeo(video_id) => {
                let url = format!("https://player.vimeo.com/video/{video_id}");

                ctx.html().iframe().attr(attr!(
                    "src" => &url,
                    "frameborder" => "0",
                    "allow" => "autoplay; fullscreen; picture-in-picture",
                    "allowfullscreen",
                ));
            }

            LegacyEmbed::GithubGist(username, hash) => {
                let url = format!("https://gist.github.com/{username}/{hash}.js");

                ctx.html().script().attr(attr!("src" => &url));
            }

            LegacyEmbed::GitlabSnippet(snippet_id) => {
                let url = format!("https://gitlab.com/-/snippets/{snippet_id}.js");

                ctx.html().script().attr(attr!("src" => &url));
            }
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
