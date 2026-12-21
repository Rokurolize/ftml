#[path = "../examples/support/user_directory.rs"]
mod user_directory;

use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::{PageExistenceResolver, html::HtmlRender};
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

struct EmptySite;

impl PageExistenceResolver for EmptySite {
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
    let (tree, _) = ftml::parse(&tokens, &page, &settings).into();
    let output =
        HtmlRender.render_with_resolvers(&tree, &page, &settings, &EmptySite, &users);
    let actual = output.body.replace("&#39;", "'").replace(">\n<", "><");
    assert_eq!(actual, live_html.replace(">\n<", "><"));
}
