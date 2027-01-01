use super::*;
use crate::data::{Backlinks, UserInfo};
use crate::layout::Layout;
use crate::render::html::HtmlRender;
use crate::render::html::{HtmlMeta, HtmlResourceRequirement};
use crate::settings::WikitextMode;
use crate::tree::{Embed, SocialButtons};
use std::borrow::Cow;

fn find_embed_candidate<'a, 't>(
    elements: &'a [crate::tree::Element<'t>],
) -> Option<&'a crate::tree::EmbedCandidate<'t>> {
    elements.iter().find_map(|element| match element {
        crate::tree::Element::Embed(embed) => match embed.as_ref() {
            Embed::Candidate(candidate) => Some(candidate),
            _ => None,
        },
        crate::tree::Element::Container(container) => {
            find_embed_candidate(container.elements())
        }
        _ => None,
    })
}

fn find_iframe_key(elements: &[crate::tree::Element<'_>]) -> Option<String> {
    elements.iter().find_map(|element| match element {
        crate::tree::Element::Iframe {
            url,
            source,
            attributes,
        } => serialized_key(&(
            url.as_ref().as_ref(),
            source.as_deref().map(AsRef::as_ref),
            attributes,
        )),
        crate::tree::Element::Container(container) => {
            find_iframe_key(container.elements())
        }
        _ => None,
    })
}

fn handle() -> SnapshotRenderHandle {
    let mut snapshot = RenderSnapshot::default();
    snapshot.modules.push(SnapshotModule {
        invocation_id: 4,
        outcome: ModuleRenderOutcome::Html("<b>module</b>".to_owned()),
    });
    snapshot.modules.push(SnapshotModule {
        invocation_id: 5,
        outcome: ModuleRenderOutcome::Empty,
    });
    snapshot.pages.push(SnapshotPage {
        site: "site".to_owned(),
        page: "page".to_owned(),
        exists: true,
        title: Some("Page title".to_owned()),
    });
    snapshot.users.insert("alice".to_owned(), UserInfo::dummy());
    snapshot.current_page_images = Some(vec!["a.png".to_owned()]);
    snapshot.file_urls.push(SnapshotFileUrl {
        source: FileSource::File1 {
            file: Cow::Owned("a.png".to_owned()),
        },
        url: "/files/a.png".to_owned(),
    });
    snapshot
        .code_block_link_urls
        .insert(2, "/code/2".to_owned());
    snapshot.html_block_urls.insert(3, "/html/3".to_owned());
    snapshot.mailto_enabled = false;
    snapshot.wikidot_tabview_init_script = Some("<script>tabs()</script>".to_owned());
    SnapshotRenderHandle::new(snapshot)
}

#[test]
fn snapshot_round_trips_through_json() {
    let original = handle();
    let json = serde_json::to_string(&original).unwrap();
    let restored: SnapshotRenderHandle = serde_json::from_str(&json).unwrap();
    assert_eq!(restored, original);
    assert!(
        serde_json::from_str::<RenderSnapshot>("{}")
            .unwrap()
            .mailto_enabled
    );
    let modules: RenderSnapshot =
        vec![(ModuleInvocationId(7), ModuleRenderOutcome::Empty)].into();
    assert_eq!(modules.modules[0].invocation_id, 7);
    assert_eq!(modules.modules[0].outcome, ModuleRenderOutcome::Empty);
    assert_eq!(original.snapshot(), &original.0);
}

#[test]
fn page_user_and_module_dispatch_use_snapshot_values() {
    let handle = handle();
    assert!(handle.page_exists("site", "page"));
    assert!(!handle.page_exists("site", "missing"));
    assert_eq!(
        handle.page_title("site", "page").as_deref(),
        Some("Page title")
    );
    assert_eq!(handle.page_title("site", "missing"), None);
    assert_eq!(handle.current_page_images().unwrap(), ["a.png"]);
    assert_eq!(handle.user_info("alice"), Some(UserInfo::dummy()));
    assert_eq!(handle.user_info("missing"), None);
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    for (id, expected) in [
        (4, ModuleRenderOutcome::Html("<b>module</b>".to_owned())),
        (9, ModuleRenderOutcome::Unhandled),
        (5, ModuleRenderOutcome::Empty),
    ] {
        let mut styles = Vec::new();
        let mut meta: Vec<HtmlMeta> = Vec::new();
        let mut backlinks = Backlinks::default();
        let mut requirements: Vec<HtmlResourceRequirement> = Vec::new();
        let mut ctx = ModuleRenderContext::new(
            ModuleInvocationId(id),
            &page_info,
            &settings,
            &mut styles,
            &mut meta,
            &mut backlinks,
            &mut requirements,
            false,
            false,
        );
        assert_eq!(
            handle.render_module(
                &Module::Rate {
                    arguments: Vec::new(),
                    body: None
                },
                &mut ctx,
            ),
            expected
        );
    }
}

#[test]
fn resource_dispatch_returns_serialized_values_or_defaults() {
    let mut handle = handle();
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let file = FileSource::File1 {
        file: Cow::Borrowed("a.png"),
    };
    let embed = Embed::Youtube {
        video_id: Cow::Borrowed("id"),
    };
    handle.0.embed_outcomes.insert(
        serialized_key(&embed).unwrap(),
        EmbedPolicyOutcome::AllowHtml("<iframe></iframe>".to_owned()),
    );
    let source = "[[embedvideo]]x[[/embedvideo]]";
    let video_json = format!(
        r#"{{"source":{},"payload":"x","source-sha256":{}}}"#,
        serde_json::to_string(source).unwrap(),
        serde_json::to_string(&crate::tree::SourceSha256::digest(source).to_hex())
            .unwrap(),
    );
    let video: EmbedVideo<'static> = serde_json::from_str(&video_json).unwrap();
    handle
        .0
        .embed_video_outcomes
        .insert(serialized_key(&video).unwrap(), EmbedPolicyOutcome::NoMatch);
    let gallery = Gallery::new_cow(
        Cow::Borrowed("[[gallery]]"),
        Vec::new(),
        crate::tree::GallerySelection::CurrentPageFiles,
    );
    handle.0.gallery_html.insert(
        serialized_key(&gallery).unwrap(),
        "<div>gallery</div>".to_owned(),
    );
    let social = SocialButtons::parse("twitter");
    handle.0.social_html.insert(
        serialized_key(&social).unwrap(),
        "<span>social</span>".to_owned(),
    );
    assert_eq!(
        handle.file_url(&file, &page_info, &settings).as_deref(),
        Some("/files/a.png")
    );
    assert_eq!(
        handle
            .file_url(
                &FileSource::File1 {
                    file: Cow::Borrowed("missing.png"),
                },
                &page_info,
                &settings,
            )
            .as_deref(),
        None
    );
    assert_eq!(
        handle
            .code_block_link_url(
                &CodeBlock::default(),
                NonZeroUsize::new(2).unwrap(),
                &page_info
            )
            .as_deref(),
        Some("/code/2")
    );
    assert_eq!(
        handle.html_block_url(3, "<b>x</b>", &page_info).as_deref(),
        Some("/html/3")
    );
    assert_eq!(
        handle.resolve_embed(&embed, &page_info, &settings),
        EmbedPolicyOutcome::AllowHtml("<iframe></iframe>".to_owned())
    );
    assert_eq!(
        handle.resolve_embed(
            &Embed::Youtube {
                video_id: Cow::Borrowed("missing"),
            },
            &page_info,
            &settings,
        ),
        EmbedPolicyOutcome::Default
    );
    assert_eq!(
        handle.resolve_embed_video(&video, &page_info, &settings),
        EmbedPolicyOutcome::NoMatch
    );
    let missing_video_source = "[[embedvideo]]missing[[/embedvideo]]";
    let missing_video_json = format!(
        r#"{{"source":{},"payload":"missing","source-sha256":{}}}"#,
        serde_json::to_string(missing_video_source).unwrap(),
        serde_json::to_string(
            &crate::tree::SourceSha256::digest(missing_video_source).to_hex()
        )
        .unwrap(),
    );
    let missing_video: EmbedVideo<'static> =
        serde_json::from_str(&missing_video_json).unwrap();
    assert_eq!(
        handle.resolve_embed_video(&missing_video, &page_info, &settings),
        EmbedPolicyOutcome::Default
    );
    assert_eq!(
        handle
            .render_gallery(&gallery, &page_info, &settings)
            .as_deref(),
        Some("<div>gallery</div>")
    );
    assert_eq!(
        handle
            .render_social(&social, &page_info, &settings)
            .as_deref(),
        Some("<span>social</span>")
    );
    let tree = crate::tree::SyntaxTree {
        elements: vec![crate::tree::Element::Gallery(Box::new(gallery))],
        ..crate::tree::SyntaxTree::default()
    };
    let output = crate::render::html::HtmlRender
        .render_with_handle(&tree, &page_info, &settings, &handle);
    assert!(output.body.contains("<div>gallery</div>"));
    assert!(!handle.mailto_enabled());
    assert_eq!(
        handle.wikidot_tabview_init_script(),
        Some("<script>tabs()</script>")
    );
}

#[test]
fn wikidot_embed_candidates_and_iframes_use_snapshot_policy() {
    let info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = "[[embed]]<iframe src=\"https://example.test/\"></iframe>[[/embed]]";
    let tokens = crate::tokenize(source);
    let (tree, _) = crate::parse(&tokens, &info, &settings).into();
    let candidate =
        find_embed_candidate(&tree.elements).expect("parsed Wikidot embed candidate");
    let key = serialized_key(candidate).unwrap();
    for (outcome, expected) in [
        (
            EmbedPolicyOutcome::AllowHtml("<b>allowed</b>".to_owned()),
            "<b>allowed</b>",
        ),
        (
            EmbedPolicyOutcome::NoMatch,
            "Sorry, no match for the embedded content.",
        ),
        (EmbedPolicyOutcome::Suppress, ""),
        (EmbedPolicyOutcome::Default, "<iframe"),
    ] {
        let mut snapshot = RenderSnapshot::default();
        snapshot
            .embed_candidate_outcomes
            .insert(key.clone(), outcome);
        let output = HtmlRender.render_with_handle(
            &tree,
            &info,
            &settings,
            &SnapshotRenderHandle::new(snapshot),
        );
        assert!(output.body.contains(expected), "{}", output.body);
    }

    let iframe_tokens = crate::tokenize("[[iframe https://example.test/ width=\"10\"]]");
    let (iframe_tree, _) = crate::parse(&iframe_tokens, &info, &settings).into();
    let key = find_iframe_key(&iframe_tree.elements).expect("parsed Wikidot iframe");
    let mut snapshot = RenderSnapshot::default();
    snapshot.iframe_outcomes.insert(
        key,
        EmbedPolicyOutcome::AllowHtml(
            "<iframe data-approved=\"yes\"></iframe>".to_owned(),
        ),
    );
    let output = HtmlRender.render_with_handle(
        &iframe_tree,
        &info,
        &settings,
        &SnapshotRenderHandle::new(snapshot),
    );
    assert!(
        output.body.contains("data-approved=\"yes\""),
        "{}",
        output.body
    );
}

#[test]
fn standalone_embed_srcdoc_defaults_true_and_can_be_disabled() {
    let info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = r#"[[embed]]<iframe src="https://example.test/" srcdoc="authored"></iframe>[[/embed]]"#;
    let tokens = crate::tokenize(source);
    let (tree, _) = crate::parse(&tokens, &info, &settings).into();
    let default_handle: SnapshotRenderHandle = serde_json::from_str("{}").unwrap();
    let default_output =
        HtmlRender.render_with_handle(&tree, &info, &settings, &default_handle);
    assert!(
        default_output.body.contains("srcdoc=\"authored\""),
        "{}",
        default_output.body
    );
    let disabled_handle: SnapshotRenderHandle =
        serde_json::from_str(r#"{"allowStandaloneEmbedSrcdoc":false}"#).unwrap();
    let output = HtmlRender.render_with_handle(&tree, &info, &settings, &disabled_handle);
    assert!(
        !output.body.contains("srcdoc=\"authored\""),
        "{}",
        output.body
    );
}
