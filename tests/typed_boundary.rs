use ftml::data::{KarmaLevel, PageInfo, ScoreValue, UserInfo};
use ftml::layout::Layout;
use ftml::render::text::TextRender;
use ftml::render::{PageExistenceResolver, UserInfoResolver};
use ftml::settings::{WikitextMode, WikitextSettings};
use ftml::tree::{Element, LinkLabel, LinkType, ListItem, SyntaxTree};
use serde_json::Value;
use std::borrow::Cow;

fn object_keys(value: Value) -> Vec<String> {
    let mut keys = value
        .as_object()
        .expect("serialized value must be an object")
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    keys.sort();
    keys
}

fn page_info() -> PageInfo<'static> {
    PageInfo {
        page: Cow::Borrowed("typed-page"),
        category: Some(Cow::Borrowed("component")),
        site: Cow::Borrowed("typed-site"),
        title: Cow::Borrowed("Typed Page"),
        alt_title: Some(Cow::Borrowed("Alternate Title")),
        score: ScoreValue::Integer(3),
        tags: vec![Cow::Borrowed("typed")],
        language: Cow::Borrowed("default"),
    }
}

#[test]
fn settings_public_data_is_a_closed_pure_snapshot() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let keys = object_keys(serde_json::to_value(settings).expect("settings serialize"));

    assert_eq!(
        keys,
        [
            "allow-local-paths",
            "enable-html-blocks",
            "enable-page-syntax",
            "interwiki",
            "isolate-user-ids",
            "layout",
            "list-pages-inline",
            "minify-css",
            "mode",
            "use-true-ids",
        ],
    );
}

#[test]
fn omitted_html_setting_defaults_to_enabled_and_explicit_false_survives() {
    let mut settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    settings.enable_html_blocks = false;
    let mut value = serde_json::to_value(&settings).unwrap();
    assert_eq!(
        serde_json::from_value::<WikitextSettings>(value.clone()).unwrap(),
        settings
    );
    value.as_object_mut().unwrap().remove("enable-html-blocks");
    settings.enable_html_blocks = true;
    assert_eq!(
        serde_json::from_value::<WikitextSettings>(value).unwrap(),
        settings
    );
}

#[test]
fn page_info_public_data_is_a_closed_snapshot() {
    let keys =
        object_keys(serde_json::to_value(page_info()).expect("page info serialize"));

    assert_eq!(
        keys,
        [
            "alt-title",
            "category",
            "language",
            "page",
            "score",
            "site",
            "tags",
            "title",
        ],
    );
}

fn layout_key(layout: Layout) -> &'static str {
    match layout {
        Layout::Wikidot => "wikidot",
        Layout::Wikijump => "wikijump",
    }
}

fn mode_key(mode: WikitextMode) -> &'static str {
    match mode {
        WikitextMode::Page => "page",
        WikitextMode::PageNav => "page-nav",
        WikitextMode::Draft => "draft",
        WikitextMode::ForumPost => "forum-post",
        WikitextMode::DirectMessage => "direct-message",
        WikitextMode::List => "list",
    }
}

#[test]
fn layout_and_mode_are_closed_compile_time_types() {
    assert_eq!(layout_key(Layout::Wikidot), "wikidot");
    assert_eq!(layout_key(Layout::Wikijump), "wikijump");
    assert_eq!(mode_key(WikitextMode::Page), "page");
    assert_eq!(mode_key(WikitextMode::List), "list");
}

struct SnapshotPages;

impl PageExistenceResolver for SnapshotPages {
    fn page_exists(&self, _site: &str, page: &str) -> bool {
        page == "present"
    }
}

struct SnapshotUsers;

impl UserInfoResolver for SnapshotUsers {
    fn user_info(&self, name: &str) -> Option<UserInfo<'static>> {
        (name == "ResolvedUser").then(|| UserInfo {
            user_id: 7,
            user_slug: Cow::Borrowed("resolveduser"),
            user_name: Cow::Borrowed("ResolvedUser"),
            user_karma: KarmaLevel::new(3).expect("valid karma"),
            user_avatar_data: Cow::Borrowed("data:image/png;base64,"),
            user_profile_url: Cow::Borrowed("/user:info/resolveduser"),
        })
    }
}

struct MissingUsers;

impl UserInfoResolver for MissingUsers {
    fn user_info(&self, _name: &str) -> Option<UserInfo<'static>> {
        None
    }
}

fn assert_resolver_bounds<T: Send + Sync>(resolver: &T) -> &T {
    resolver
}

#[test]
fn runtime_resolution_is_caller_supplied_and_object_safe() {
    let pages = assert_resolver_bounds(&SnapshotPages);
    let users = assert_resolver_bounds(&SnapshotUsers);
    let page_existence: &dyn PageExistenceResolver = pages;
    let user_info: &dyn UserInfoResolver = users;

    assert!(page_existence.page_exists("site", "present"));
    assert!(!page_existence.page_exists("site", "missing"));
    assert_eq!(
        user_info.user_info("ResolvedUser").map(|info| info.user_id),
        Some(7),
    );
    assert!(user_info.user_info("MissingUser").is_none());
}

#[test]
fn text_render_user_titles_use_the_supplied_resolver() {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tree = SyntaxTree {
        elements: vec![Element::User {
            name: Box::new(Cow::Borrowed("ResolvedUser")),
            show_avatar: false,
        }],
        wikitext_len: 12,
        ..SyntaxTree::default()
    };

    let elements = tree.elements.as_slice();
    let resolved = TextRender.render_partial_title_with_user_info(
        elements,
        &page_info,
        &settings,
        tree.wikitext_len,
        &SnapshotUsers,
    );
    let missing = TextRender.render_partial_title_with_user_info(
        elements,
        &page_info,
        &settings,
        tree.wikitext_len,
        &MissingUsers,
    );

    assert_eq!(resolved, "ResolvedUser");
    assert_ne!(missing, "ResolvedUser");
    assert!(missing.contains("ResolvedUser"), "{missing}");
}
fn collect_toc_labels(elements: &[Element], labels: &mut Vec<String>) {
    for element in elements {
        match element {
            Element::Link {
                ltype: LinkType::TableOfContents,
                label,
                ..
            } => {
                if let LinkLabel::Text(text) = label.as_ref() {
                    labels.push(text.to_string());
                }
            }
            Element::Container(container) => {
                collect_toc_labels(container.elements(), labels)
            }
            Element::List { items, .. } => {
                for item in items.iter() {
                    match item {
                        ListItem::Elements { elements, .. } => {
                            collect_toc_labels(elements, labels)
                        }
                        ListItem::SubList { element } => {
                            collect_toc_labels(
                                std::slice::from_ref(element.as_ref()),
                                labels,
                            )
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn parse_toc_labels(user_info: &dyn UserInfoResolver) -> Vec<String> {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = "+ [[user ResolvedUser]]".to_owned();
    ftml::preprocess_for_layout(&mut source, Layout::Wikidot);
    let tokenization = ftml::tokenize(&source);
    let outcome = ftml::parsing::parse_with_user_info(
        &tokenization,
        &page_info,
        &settings,
        user_info,
    );
    let (tree, errors) = outcome.into();
    assert!(errors.is_empty(), "{errors:?}");
    let mut labels = Vec::new();
    collect_toc_labels(&tree.table_of_contents, &mut labels);
    labels
}

#[test]
fn parse_user_toc_labels_use_the_supplied_resolver() {
    assert_eq!(parse_toc_labels(&SnapshotUsers), ["ResolvedUser"]);
    let missing = parse_toc_labels(&MissingUsers);
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert_ne!(missing[0], "ResolvedUser");
    assert!(missing[0].contains("ResolvedUser"), "{missing:?}");
}
