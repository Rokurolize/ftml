#[path = "../examples/support/user_directory.rs"]
mod user_directory;

use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::{PageExistenceResolver, UserInfoResolver, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use serde::Deserialize;
use std::borrow::Cow;
use user_directory::UserDirectory;

#[derive(Deserialize)]
struct Capture {
    source: String,
    users: UserDirectory,
    live_html: String,
}

struct Images(Vec<String>);

impl PageExistenceResolver for Images {
    fn current_page_images(&self) -> Option<&[String]> {
        Some(&self.0)
    }
    fn page_exists(&self, _: &str, _: &str) -> bool {
        false
    }
}

#[test]
fn refcorr377_saved_page_with_recorded_users() {
    let Capture {
        mut source,
        users,
        live_html,
    } = serde_json::from_str(include_str!("fixtures/refcorr377.json")).unwrap();
    let page = PageInfo {
        page: Cow::Borrowed("ftml-coverage-b1-20261222-7eac-01"),
        category: None,
        site: Cow::Borrowed("sandbox-for-codex"),
        title: Cow::Borrowed("refcorr376-b1"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    };
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokens = ftml::tokenize(&source);
    let (tree, _) =
        ftml::parsing::parse_with_user_info(&tokens, &page, &settings, &users).into();
    let output = HtmlRender.render_with_resolvers(
        &tree,
        &page,
        &settings,
        &Images(vec![]),
        &users,
    );
    let actual = output.body.replace("&#39;", "'").replace(">\n<", "><");
    assert_eq!(actual, live_html.replace(">\n<", "><"));
}

#[test]
fn recorded_directory_matches_slugged_display_names_and_keeps_null_entries() {
    let users: UserDirectory =
        serde_json::from_str(r#"{"lt-flops":{"id":42,"name":"Lt Flops"},"xiy":null}"#)
            .expect("recorded directory");
    let resolved = users.user_info("Lt Flops").expect("slugged account");
    assert_eq!(resolved.user_id, 42);
    assert_eq!(resolved.user_slug, "lt-flops");
    assert_eq!(
        resolved.user_profile_url,
        "https://www.wikidot.com/user:info/lt-flops"
    );
    assert!(users.user_info("xiy").is_none());
    assert!(users.user_info("Lt Flops").is_some());
}

fn render_with_images(page: &'static str, source: &str, images: Images) -> String {
    let page_info = PageInfo {
        page: Cow::Borrowed(page),
        category: None,
        site: Cow::Borrowed("sandbox-for-codex"),
        title: Cow::Borrowed("Test"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    };
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = source.to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = ftml::tokenize(&source);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    HtmlRender
        .render_with_page_existence(&tree, &page_info, &settings, &images)
        .body
}

#[test]
fn refcorr376_and_378_gallery_uses_the_current_revision_files() {
    let page = "wpr-refcorr376-b1-27df586c";
    let source = "[[gallery]]\n\n[[gallery size=\"original\"]]\n\n[[image :first]]";
    let empty = render_with_images(page, source, Images(vec![]));
    assert_eq!(empty, r#"<div class="error-block">Sorry, we couldn't find any images attached to this page.</div>"#.repeat(2));
    let html = render_with_images(page, source, Images(vec!["test-image.png".into()]));
    let base = format!("/local--resized-images/{page}/test-image.png");
    for size in ["thumbnail", "medium"] {
        assert!(html.contains(&format!(
            r#"<a href="{base}/medium.jpg"><img src="{base}/{size}.jpg" alt="" /></a>"#
        )));
    }
    let ids: Vec<_> = html
        .split("id=\"gallery-box-")
        .skip(1)
        .map(|tail| tail.split_once('"').unwrap().0)
        .collect();
    assert_eq!(ids.len(), 2);
    for id in ids {
        assert!(html.contains(&format!("jQuery('#gallery-box-{id} a').lightBox()")));
    }
    assert!(html.ends_with(&format!(r#"<img src="/local--files/{page}/test-image.png" alt="test-image.png" class="image">"#)));
}
