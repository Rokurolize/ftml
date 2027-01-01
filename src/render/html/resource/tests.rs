#[path = "layout/tests.rs"]
mod layout;

#[path = "frames/tests.rs"]
mod frames;

use super::{HtmlOutput, HtmlRender};
use crate::data::{PageInfo, UserInfo};
use crate::layout::Layout;
use crate::render::{
    AttachmentPolicyOutcome, DirectIframe, EmbedPolicyOutcome, HtmlBlockOutput,
    HtmlBlockResource, IframeResource, ModuleRenderer, PageExistenceResolver, Render,
    ResolvedGalleryItem, ResourcePolicyResolver, ResourceUrl, SocialRenderContext,
    UrlPolicyOutcome, UserInfoResolver,
};
use crate::settings::{WikitextMode, WikitextSettings};
use crate::tree::{
    CodeBlock, Embed, EmbedCandidate, EmbedKind, EmbedVideo, FileSource, Gallery,
    GallerySelection, LinkLocation, ResourceRef, SocialButtons, SyntaxTree,
};
use std::collections::HashSet;
use std::num::NonZeroUsize;

#[derive(Default)]
struct Policy {
    approve_embeds: bool,
    approve_iframe: bool,
    iframe_override: Option<EmbedPolicyOutcome>,
    embed_candidate_override: Option<EmbedPolicyOutcome>,
    html: bool,
    urls: bool,
    gallery: bool,
    social: bool,
    tabs: bool,
    no_mailto: bool,
}

impl ModuleRenderer for Policy {}

impl PageExistenceResolver for Policy {
    fn page_exists(&self, _: &str, _: &str) -> bool {
        true
    }
    fn current_page_images(&self) -> Option<&[String]> {
        None
    }
}

impl UserInfoResolver for Policy {
    fn user_info(&self, _: &str) -> Option<UserInfo<'static>> {
        None
    }
}

impl ResourcePolicyResolver for Policy {
    fn resolve_embed(
        &self,
        embed: &Embed<'_>,
        _: &PageInfo<'_>,
        _: &WikitextSettings,
    ) -> EmbedPolicyOutcome {
        if !self.approve_embeds {
            return EmbedPolicyOutcome::Default;
        }
        match embed {
            Embed::Youtube { .. } => EmbedPolicyOutcome::NoMatch,
            _ => {
                EmbedPolicyOutcome::AllowHtml("<embed-approved></embed-approved>".into())
            }
        }
    }

    fn resolve_embed_candidate(
        &self,
        candidate: &EmbedCandidate<'_>,
        _: &PageInfo<'_>,
        _: &WikitextSettings,
    ) -> EmbedPolicyOutcome {
        if let Some(outcome) = &self.embed_candidate_override {
            return outcome.clone();
        }
        if !self.approve_embeds {
            return EmbedPolicyOutcome::Default;
        }

        assert!(candidate.source.contains(candidate.body.as_ref()));
        if candidate.body.contains("suppress") {
            return EmbedPolicyOutcome::Suppress;
        }
        if candidate.body.contains("error") {
            return EmbedPolicyOutcome::NoMatch;
        }
        match candidate.kind {
            EmbedKind::Embed => EmbedPolicyOutcome::Default,
            EmbedKind::Audio => {
                EmbedPolicyOutcome::AllowHtml("<audio-approved></audio-approved>".into())
            }
            EmbedKind::Video => {
                EmbedPolicyOutcome::AllowHtml("<video-approved></video-approved>".into())
            }
        }
    }

    fn resolve_embed_video(
        &self,
        _: &EmbedVideo<'_>,
        _: &PageInfo<'_>,
        _: &WikitextSettings,
    ) -> EmbedPolicyOutcome {
        if self.approve_embeds {
            EmbedPolicyOutcome::Suppress
        } else {
            EmbedPolicyOutcome::Default
        }
    }

    fn resolve_iframe(
        &self,
        frame: IframeResource<'_>,
        _: &PageInfo<'_>,
        _: &WikitextSettings,
    ) -> EmbedPolicyOutcome {
        if let Some(outcome) = &self.iframe_override {
            return outcome.clone();
        }
        if self.approve_iframe {
            assert!(frame.source.unwrap().contains(frame.url));
            assert_eq!(
                frame.attributes.get().get("width").map(AsRef::as_ref),
                Some("420")
            );
            EmbedPolicyOutcome::AllowHtml("<iframe-approved></iframe-approved>".into())
        } else {
            EmbedPolicyOutcome::Default
        }
    }

    fn resolve_html_block(
        &self,
        block: HtmlBlockResource<'_>,
        _: &PageInfo<'_>,
        _: &WikitextSettings,
    ) -> HtmlBlockOutput {
        if !self.html {
            return HtmlBlockOutput::Default;
        }
        if block.contents.contains("blocked html") {
            return HtmlBlockOutput::Suppress;
        }
        match block.index.unwrap().get() {
            1 => HtmlBlockOutput::Hosted("/owned/html/1?a=1&b=2".into()),
            2 => HtmlBlockOutput::Direct(DirectIframe {
                src: Some("/direct".into()),
                attributes: vec![
                    ("src".into(), Some("/second&third".into())),
                    ("allowfullscreen".into(), None),
                    ("title".into(), Some("a\"b".into())),
                    ("bad key".into(), Some("discarded".into())),
                ],
            }),
            3 => HtmlBlockOutput::Isolated {
                srcdoc: block.contents.to_owned(),
            },
            4 => HtmlBlockOutput::Direct(DirectIframe {
                src: None,
                attributes: vec![("allowfullscreen".into(), None)],
            }),
            5 => HtmlBlockOutput::Suppress,
            _ => unreachable!(),
        }
    }

    fn resolve_url(
        &self,
        request: ResourceUrl<'_>,
        _: &PageInfo<'_>,
        _: &WikitextSettings,
    ) -> UrlPolicyOutcome {
        if !self.urls {
            return UrlPolicyOutcome::Default;
        }
        match request {
            ResourceUrl::FileLink("local.txt") => {
                UrlPolicyOutcome::Replace("/local-policy".into())
            }
            ResourceUrl::FileLink(_) => UrlPolicyOutcome::Deny,
            ResourceUrl::Image(FileSource::Url(url)) if url.contains("blocked") => {
                UrlPolicyOutcome::Deny
            }
            ResourceUrl::Image(_) => UrlPolicyOutcome::Replace("/image-policy".into()),
            ResourceUrl::Link {
                location: LinkLocation::Url(url),
                ..
            } if url.contains("deny") => UrlPolicyOutcome::Deny,
            ResourceUrl::Link {
                location: LinkLocation::Url(url),
                ..
            } if url == "/rewrite-to-mail" => {
                UrlPolicyOutcome::Replace("mailto:rewritten@example.test".into())
            }
            ResourceUrl::Link {
                location: LinkLocation::Url(url),
                ..
            } if url.contains("javascript:") || url == "/rewrite" => {
                UrlPolicyOutcome::Replace("/link-policy".into())
            }
            _ => UrlPolicyOutcome::Default,
        }
    }

    fn resolve_attachment_image(
        &self,
        request: ResourceUrl<'_>,
        _: &PageInfo<'_>,
        _: &WikitextSettings,
    ) -> AttachmentPolicyOutcome {
        if !self.urls {
            return AttachmentPolicyOutcome::Default;
        }
        match request {
            ResourceUrl::AttachmentImage {
                file: "allowed.png",
                page,
                size,
            } => {
                assert!(page.is_none());
                assert!(size.is_some());
                AttachmentPolicyOutcome::Replace {
                    display: "/display".into(),
                    original: "/original".into(),
                }
            }
            _ => AttachmentPolicyOutcome::Deny,
        }
    }

    fn resolve_code_block_link(
        &self,
        block: &CodeBlock<'_>,
        index: NonZeroUsize,
        _: &PageInfo<'_>,
    ) -> UrlPolicyOutcome {
        if !self.urls {
            return UrlPolicyOutcome::Default;
        }
        match block.name.as_deref().unwrap() {
            "allowed" => {
                assert_eq!(index.get(), 2);
                UrlPolicyOutcome::Replace("/code-policy".into())
            }
            "default" => UrlPolicyOutcome::Default,
            "denied" => UrlPolicyOutcome::Deny,
            other => panic!("code block {other} should not be eligible"),
        }
    }

    fn resolve_gallery(
        &self,
        gallery: &Gallery<'_>,
        _: &PageInfo<'_>,
        _: &WikitextSettings,
    ) -> Option<Vec<ResolvedGalleryItem>> {
        if !self.gallery {
            return None;
        }
        Some(match gallery.selection() {
            GallerySelection::CurrentPageFiles => Vec::new(),
            GallerySelection::Explicit(entries) => entries
                .iter()
                .filter_map(|entry| {
                    let source = entry.image().source();
                    if source == "blocked.png" {
                        return None;
                    }
                    Some(ResolvedGalleryItem {
                        href: "/full".into(),
                        image_url: "/small".into(),
                        alt: entry.argument("alt").unwrap_or_default().into(),
                        target_blank: source.starts_with('*'),
                    })
                })
                .rev()
                .collect(),
        })
    }

    fn render_social_with_context(
        &self,
        _: &SocialButtons,
        context: SocialRenderContext<'_>,
        info: &PageInfo<'_>,
        _: &WikitextSettings,
    ) -> Option<String> {
        (self.social && context.index != 1).then(|| {
            format!(
                "<social id=\"{}\" data-page=\"{}\" data-index=\"{}\"></social>",
                context.id, info.page, context.index
            )
        })
    }

    fn wikidot_tabview_init_script(&self) -> Option<&str> {
        self.tabs.then_some("<script>tab_init()</script>")
    }

    fn mailto_enabled(&self) -> bool {
        !self.no_mailto
    }
}

fn render(source: &str, layout: Layout, handle: &Policy) -> HtmlOutput {
    let info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
    let source = crate::tokenize(source);
    let (tree, _) = crate::parse(&source, &info, &settings).into();
    HtmlRender.render_with_handle(&tree, &info, &settings, handle)
}

#[test]
fn typed_gallery_arguments_are_shared_with_the_native_renderer() {
    let source = concat!(
        "[[gallery viewer=\"false\"]]\n",
        ": *photo.png alt=\"An \"inner\" title\" link=\"/a\"\n",
        ": /other/photo.png alt='Polski \\'tytuł\\''\n",
        ": blocked.png alt=\"Blocked\"\n",
        "[[/gallery]]\n\n[[gallery]]",
    );
    let normal = render(source, Layout::Wikidot, &Policy::default());
    assert!(
        normal.body.contains("alt=\"An &quot;inner&quot; title\""),
        "{}",
        normal.body
    );
    assert_eq!(normal.resource_requirements.len(), 1);
    let resolved = render(
        source,
        Layout::Wikidot,
        &Policy {
            gallery: true,
            ..Policy::default()
        },
    );
    assert!(resolved.resource_requirements.is_empty());
    assert!(
        resolved.body.contains("alt=\"An &quot;inner&quot; title\""),
        "{}",
        resolved.body
    );
    assert!(
        resolved.body.contains("Polski 'tytuł'"),
        "{}",
        resolved.body
    );
    assert!(
        resolved.body.contains("target=\"_blank\""),
        "{}",
        resolved.body
    );
    assert!(
        resolved.body.contains("couldn't find any images attached"),
        "{}",
        resolved.body
    );
    assert!(!resolved.body.contains("Blocked"), "{}", resolved.body);
    assert!(!resolved.body.contains("lightBox"), "{}", resolved.body);
}

#[test]
fn cached_gallery_with_legacy_arguments_discovers_and_renders_canonical_entry() {
    let info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokens = crate::tokenize(
        "[[gallery]]\n: photo.png alt=\"An \"inner\" title\" link=\"/photo\"\n[[/gallery]]",
    );
    let (fresh, errors) = crate::parse(&tokens, &info, &settings).into();
    assert!(errors.is_empty(), "{errors:?}");
    let mut legacy = serde_json::to_value(&fresh).unwrap();
    let entry = &mut legacy["elements"][0]["data"]["selection"]["entries"][0];
    assert!(entry.is_object(), "{entry:?}");
    entry["arguments"] =
        serde_json::json!([{"source": "alt=\"An \"", "name": "alt", "value": "An "}]);

    let restored: SyntaxTree = serde_json::from_value(legacy.clone()).unwrap();
    assert_eq!(restored.galleries(), fresh.galleries());
    let body = HtmlRender.render(&fresh, &info, &settings).body;
    assert!(
        body.contains("alt=\"An &quot;inner&quot; title\""),
        "{body}"
    );
    assert!(body.contains("href=\"/photo\""), "{body}");
    assert_eq!(HtmlRender.render(&restored, &info, &settings).body, body);

    legacy["elements"][0]["data"]["selection"]["entries"][0]["arguments"][0]["value"] =
        serde_json::json!("forged");
    assert!(serde_json::from_value::<SyntaxTree>(legacy).is_err());
}

#[test]
fn native_gallery_applies_policy_to_authored_links() {
    let body = render(
        concat!(
            "[[gallery]]\n",
            ": p/a.png link=\"/deny\"\n",
            ": p/b.png link=\"mailto:reader@example.test\"\n",
            ": p/c.png link=\"/rewrite-to-mail\"\n",
            ": p/d.png link=\"*/rewrite\"\n",
            "[[/gallery]]",
        ),
        Layout::Wikidot,
        &Policy {
            urls: true,
            no_mailto: true,
            ..Policy::default()
        },
    )
    .body;
    for file in ["a.png", "b.png", "c.png"] {
        assert!(
            body.contains(&format!("<td><img src=\"/local--resized-images/p/{file}/")),
            "{body}"
        );
    }
    assert_eq!(body.matches("<a ").count(), 1, "{body}");
    assert!(
        body.contains("<a href=\"/link-policy\" target=\"_blank\">"),
        "{body}"
    );
}

#[test]
fn url_policy_applies_to_file_image_attachment_and_link_paths() {
    let source = concat!(
        "[[file local.txt | Local]][[file blocked.txt | Blocked]]\n",
        "[[image https://example.test/direct.png link=\"/deny\"]]\n",
        "[[image allowed.png size=\"small\"]]\n",
        "[[image blocked.png size=\"small\"]]\n",
        "[javascript:void(0) Script] [/deny Unlinked]",
    );
    let default = render(source, Layout::Wikidot, &Policy::default()).body;
    assert!(!default.contains("javascript:void"), "{default}");
    let html = render(
        source,
        Layout::Wikidot,
        &Policy {
            urls: true,
            ..Policy::default()
        },
    )
    .body;
    for present in [
        "/local-policy",
        "/image-policy",
        "/display",
        "/original",
        "/link-policy",
        "Unlinked",
    ] {
        assert!(html.contains(present), "{present}: {html}");
    }
    for absent in ["/deny", "blocked.txt", "blocked.png", "javascript:"] {
        assert!(!html.contains(absent), "{absent}: {html}");
    }
}

#[test]
fn wikijump_image_policy_drops_denied_links_and_can_route_links() {
    let source = concat!(
        "[[image https://example.test/one.png link=\"/deny\"]]\n",
        "[[image https://example.test/two.png link=\"/rewrite\"]]\n",
        "[[image https://example.test/blocked.png]]",
    );
    let policy = Policy {
        urls: true,
        ..Policy::default()
    };
    let body = render(source, Layout::Wikijump, &policy).body;
    assert!(body.contains("href=\"/link-policy\""), "{body}");
    assert!(!body.contains("href=\"/deny\""), "{body}");
    assert_eq!(body.matches("src=\"/image-policy\"").count(), 2, "{body}");
}

#[test]
fn authored_anchor_and_image_links_obey_url_and_mail_policy_in_both_layouts() {
    let source = concat!(
        "[[a href=\"mailto:reader@example.test\"]]Mail[[/a]]\n",
        "[[a href=\"/deny\"]]Denied[[/a]]\n",
        "[[a href=\"/rewrite\"]]Rewritten[[/a]]\n",
        "[[a href=\"/rewrite-to-mail\"]]Rewritten mail[[/a]]\n",
        "[[image https://example.test/i.png link=\"mailto:reader@example.test\"]]\n",
        "[[image https://example.test/j.png link=\"/rewrite-to-mail\"]]",
    );
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        for no_mailto in [true, false] {
            let body = render(
                source,
                layout,
                &Policy {
                    urls: true,
                    no_mailto,
                    ..Policy::default()
                },
            )
            .body;
            assert_eq!(
                body.matches("mailto:").count(),
                if no_mailto { 0 } else { 4 },
                "{body}"
            );
            assert!(!body.contains("href=\"/deny\""), "{body}");
            assert!(body.contains("href=\"/link-policy\""), "{body}");
            assert!(body.contains("Denied</a>"), "{body}");
            assert_eq!(body.matches("<img").count(), 2, "{body}");
        }
    }
}

#[test]
fn marker_adjacent_email_respects_mail_policy() {
    let source = "**reader@example.test** [reader@example.test //Read//]";
    for (layout, class) in [
        (Layout::Wikidot, "wiki-email"),
        (Layout::Wikijump, "wj-email"),
    ] {
        let enabled = render(source, layout, &Policy::default()).body;
        assert!(enabled.contains(class), "{enabled}");
        let disabled = render(
            source,
            layout,
            &Policy {
                no_mailto: true,
                ..Policy::default()
            },
        )
        .body;
        assert!(!disabled.contains(class), "{disabled}");
        assert!(disabled.contains("reader@example.test"), "{disabled}");
        assert!(disabled.contains("Read"), "{disabled}");
    }
}

#[test]
fn code_replacements_and_denials_respect_the_legacy_allowlist_and_source_index() {
    let source = concat!(
        "[[code name=\"excluded\"]]first[[/code]]\n\n",
        "[[code name=\"allowed\"]]second[[/code]]\n\n",
        "[[code name=\"denied\"]]third[[/code]]\n\n",
        "[[code name=\"default\"]]fourth[[/code]]",
    );
    let info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let tokenization = crate::tokenize(source);
    let (tree, _) = crate::parse(&tokenization, &info, &settings).into();
    let allowlist = HashSet::from(["allowed".into(), "denied".into(), "default".into()]);
    let html = HtmlRender
        .render_with_handle_and_code_link_allowlist(
            &tree,
            &info,
            &settings,
            &Policy {
                urls: true,
                ..Policy::default()
            },
            Some(&allowlist),
        )
        .body;
    assert!(html.contains("href=\"/code-policy\""), "{html}");
    assert!(html.contains("/default\""), "{html}");
    assert!(
        !html.contains("/denied") && !html.contains("/excluded"),
        "{html}"
    );
    assert_eq!(html.matches("class=\"wj-code-link\"").count(), 2, "{html}");
    let missing = PageInfo {
        page: cow!(""),
        ..info
    };
    let html = HtmlRender
        .render_with_handle_and_code_link_allowlist(
            &tree,
            &missing,
            &settings,
            &Policy {
                urls: true,
                ..Policy::default()
            },
            Some(&allowlist),
        )
        .body;
    assert_eq!(html.matches("class=\"wj-code-link\"").count(), 1, "{html}");
    assert!(html.contains("href=\"/code-policy\""), "{html}");
}

#[test]
fn social_tabview_and_mail_policy_preserve_occurrences() {
    let source = concat!(
        "[[social]]\n\n",
        "[[tabview]]\n[[tab First]]\n[[social]]\n[[/tab]]\n[[/tabview]]\n\n",
        "[[tabview]]\n[[tab Second]]\n[[social]]\n[[/tab]]\n[[/tabview]]\n\n",
        "reader@example.test & [reader@example.test A & B] [mailto:saved@example.test Plain]",
    );
    let handle = Policy {
        social: true,
        tabs: true,
        no_mailto: true,
        ..Policy::default()
    };
    let first = render(source, Layout::Wikidot, &handle);
    let second = render(source, Layout::Wikidot, &handle);
    assert_eq!(first.body, second.body);
    assert_eq!(
        first.body.matches("tab_init()").count(),
        first.body.matches("class=\"yui-navset\"").count()
    );
    assert_eq!(
        first.body.matches("tab_init()").count(),
        2,
        "{}",
        first.body
    );
    assert!(first.body.contains("data-index=\"0\""), "{}", first.body);
    assert!(first.body.contains("data-index=\"2\""), "{}", first.body);
    assert_eq!(
        first.body.matches("wj-social-").count(),
        3,
        "{}",
        first.body
    );
    assert_eq!(
        first.resource_requirements.len(),
        1,
        "{:?}",
        first.resource_requirements
    );
    assert!(first.body.contains("reader@example.test"), "{}", first.body);
    assert!(!first.body.contains("wiki-email"), "{}", first.body);
    assert!(!first.body.contains("mailto:"), "{}", first.body);
}

#[test]
fn nested_tabview_with_lifted_panels_initializes_each_emitted_root_once() {
    let source = include_str!(
        "../../../../test/tabview/nested-view-stray-tab-close-lifted-to-outer/input.ftml"
    );
    let output = render(
        source,
        Layout::Wikidot,
        &Policy {
            tabs: true,
            ..Policy::default()
        },
    );
    assert_eq!(
        output.body.matches("class=\"yui-navset\"").count(),
        2,
        "{}",
        output.body
    );
    assert_eq!(
        output.body.matches("tab_init()").count(),
        2,
        "{}",
        output.body
    );
    let (nested, outer) = output.body.split_once("<br>[[/tab]]<br>").unwrap();
    let initialized_root = "</div><script>tab_init()</script>";
    assert_eq!(nested.matches(initialized_root).count(), 1, "{nested}");
    assert_eq!(outer.matches(initialized_root).count(), 1, "{outer}");
    assert!(output.resource_requirements.is_empty());
}

#[test]
fn resource_discovery_survives_round_trip_without_rewriting_the_tree() {
    let info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = crate::tokenize(concat!(
        "[[html]]\n<b>x</b>\n[[/html]]\n",
        "[[div]]\n[[iframe https://example.test/]]\n[[/div]]\n\n[[gallery]]\n",
        "[[footnote]]A [[embedvideo]]<iframe src=\"https://example.test/v\"></iframe>[[/embedvideo]][[/footnote]]\n",
        "[[bibliography]]\n: entry : [[embed]]<iframe src=\"https://example.test/b\"></iframe>[[/embed]]\n[[/bibliography]]\n\n",
        "[[social]]\n[[image new.png]]\n[[file new.png]]\n[/local--files/p/new.png File]\n\n",
        "[[code]]\ncontent\n[[/code]]\n\n",
        "[[tabview]]\n[[tab A]]\ncontent\n[[/tab]]\n[[/tabview]]",
    ));
    let (tree, _) = crate::parse(&source, &info, &settings).into();
    let owned = tree.to_owned();
    let before = serde_json::to_string(&owned).unwrap();
    let round_trip: SyntaxTree<'static> = serde_json::from_str(&before).unwrap();
    assert_eq!(round_trip.galleries().len(), 1);
    let embeds = round_trip.embeds();
    assert_eq!(embeds.len(), 2);
    assert_eq!(embeds[0].name(), "EmbedVideo");
    assert_eq!(embeds[0].direct_url(), "https://example.test/v");
    assert_eq!(embeds[1].name(), "Embed");
    assert_eq!(embeds[1].direct_url(), "https://example.test/b");
    assert!(
        matches!(round_trip.resources()[0], ResourceRef::Html { index: Some(index), .. } if index.get() == 1)
    );
    assert!(round_trip.resources().iter().any(|resource| matches!(
        resource,
        ResourceRef::Iframe {
            source: Some(_),
            ..
        }
    )));
    assert_eq!(serde_json::to_string(&owned).unwrap(), before);
    let _ = HtmlRender.render(&round_trip, &info, &settings);
}
