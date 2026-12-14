use ftml::data::PageRef;
use ftml::data::{PageInfo, ScoreValue};
use ftml::includes::{FetchedPage, IncludeRef, Includer};
use ftml::layout::Layout;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use ftml::tree::{CodeBlock, Element, SyntaxTree};
use std::borrow::Cow;
use std::collections::HashSet;

fn dummy_page_info() -> PageInfo<'static> {
    PageInfo {
        page: Cow::Borrowed("some-page"),
        category: None,
        site: Cow::Borrowed("sandbox"),
        title: Cow::Borrowed("A page for the age"),
        alt_title: None,
        score: ScoreValue::Float(69.0),
        tags: vec![Cow::Borrowed("tale"), Cow::Borrowed("_cc")],
        language: Cow::Borrowed("default"),
    }
}

fn page_info<'a>(page: &'a str, category: Option<&'a str>) -> PageInfo<'a> {
    PageInfo {
        page: Cow::Borrowed(page),
        category: category.map(Cow::Borrowed),
        site: Cow::Borrowed("sandbox"),
        title: Cow::Borrowed("Title"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("default"),
    }
}

fn render_code_page(
    source: &str,
    page: &str,
    category: Option<&str>,
    layout: Layout,
) -> String {
    render_code_page_in_mode(source, page, category, WikitextMode::Page, layout)
}

fn render_code_page_in_mode(
    source: &str,
    page: &str,
    category: Option<&str>,
    mode: WikitextMode,
    layout: Layout,
) -> String {
    render_code_page_in_mode_with_allowlist(source, page, category, mode, layout, None)
}

fn render_code_page_with_allowlist(
    source: &str,
    page: &str,
    category: Option<&str>,
    layout: Layout,
    allowed_code_link_names: Option<&HashSet<String>>,
) -> String {
    render_code_page_in_mode_with_allowlist(
        source,
        page,
        category,
        WikitextMode::Page,
        layout,
        allowed_code_link_names,
    )
}

fn render_code_page_in_mode_with_allowlist(
    source: &str,
    page: &str,
    category: Option<&str>,
    mode: WikitextMode,
    layout: Layout,
    allowed_code_link_names: Option<&HashSet<String>>,
) -> String {
    let info = page_info(page, category);
    let settings = WikitextSettings::from_mode(mode, layout);
    let tokenization = ftml::tokenize(source);
    let (tree, errors) = ftml::parse(&tokenization, &info, &settings).into();
    assert!(errors.is_empty(), "{errors:?}");
    HtmlRender
        .render_with_code_link_allowlist(&tree, &info, &settings, allowed_code_link_names)
        .body
}

fn render_named_code(name: &str, category: Option<&str>) -> String {
    render_code_page(
        &format!("[[code name=\"{name}\"]]x[[/code]]"),
        "some-page",
        category,
        Layout::Wikijump,
    )
}

#[test]
fn named_code_link_uses_uncategorized_page_slug() {
    let html = render_named_code("Alpha Block", None);

    assert!(
        html.contains(
            r#"<a class="wj-code-link" href="/local--code/some-page/alpha-block">/local--code/some-page/alpha-block</a>"#
        ),
        "{html}",
    );
}

#[test]
fn named_code_link_uses_real_category_full_slug() {
    let html = render_named_code("Alpha Block", Some("scp"));

    assert!(
        html.contains(r#"href="/local--code/scp:some-page/alpha-block""#),
        "{html}",
    );
}

#[test]
fn named_code_link_treats_default_category_as_uncategorized() {
    let html = render_named_code("Alpha Block", Some("_default"));

    assert!(
        html.contains(r#"href="/local--code/some-page/alpha-block""#),
        "{html}",
    );
}

#[test]
fn unnamed_code_block_has_no_link() {
    let html =
        render_code_page("[[code]]x[[/code]]", "some-page", None, Layout::Wikijump);

    assert!(html.contains("wj-code-panel"), "{html}");
    assert!(!html.contains("wj-code-link"), "{html}");
}

#[test]
fn code_link_suppressed_when_show_link_is_false() {
    let html = render_code_page(
        "[[code name=\"alpha\" link=\"false\"]]x[[/code]]",
        "some-page",
        None,
        Layout::Wikijump,
    );

    assert!(html.contains("wj-code-panel"), "{html}");
    assert!(!html.contains("wj-code-link"), "{html}");
}

#[test]
fn ineligible_code_link_names_have_no_link() {
    for name in ["", "12345", &"a".repeat(33)] {
        let html = render_named_code(name, None);
        assert!(!html.contains("wj-code-link"), "{name:?}: {html}");
    }
}

#[test]
fn code_link_name_accepts_thirty_two_characters() {
    let name = "a".repeat(32);
    let html = render_named_code(&name, None);

    assert!(
        html.contains(&format!(r#"href="/local--code/some-page/{name}""#)),
        "{html}",
    );
}

#[test]
fn duplicate_code_link_names_only_first_block_links() {
    let html = render_code_page(
        "[[code name=\"dup\"]]a[[/code]]\n[[code name=\"dup\"]]b[[/code]]",
        "some-page",
        None,
        Layout::Wikijump,
    );

    assert_eq!(html.matches("wj-code-panel").count(), 2, "{html}");
    assert_eq!(html.matches("wj-code-link").count(), 1, "{html}");
    assert!(
        html.contains(r#"href="/local--code/some-page/dup""#),
        "{html}",
    );
}

#[test]
fn linkless_first_duplicate_code_link_name_suppresses_later_link() {
    let html = render_code_page(
        "[[code name=\"dup\" link=\"false\"]]a[[/code]]\n[[code name=\"dup\"]]b[[/code]]",
        "some-page",
        None,
        Layout::Wikijump,
    );

    assert!(!html.contains("wj-code-link"), "{html}");
}

fn assert_single_link_inside_footnote_list(html: &str) {
    assert_eq!(html.matches("wj-code-link").count(), 1, "{html}");
    let link = html.find("wj-code-link").expect("one code link");
    let footnote_list = html.find("wj-footnote-list").expect("footnote list");
    assert!(link > footnote_list, "{html}");
    assert!(
        html.contains(r#"href="/local--code/some-page/dup""#),
        "{html}",
    );
}

#[test]
fn footnote_duplicate_links_source_owner() {
    for source in [
        "[[footnote]]\n[[code name=\"dup\"]]\nA\n[[/code]]\n[[/footnote]]\n[[code name=\"dup\"]]\nB\n[[/code]]",
        "[[footnote]][[code name=\"dup\"]]A[[/code]][[/footnote]]\n[[code name=\"dup\"]]B[[/code]]",
    ] {
        let html = render_code_page(source, "some-page", None, Layout::Wikijump);

        assert_eq!(html.matches("wj-code-panel").count(), 2, "{source}: {html}");
        assert_single_link_inside_footnote_list(&html);
    }
}

#[test]
fn footnote_duplicate_owner_link_false_suppresses_all() {
    let html = render_code_page(
        "[[footnote]]\n[[code name=\"dup\" link=\"false\"]]\nA\n[[/code]]\n[[/footnote]]\n[[code name=\"dup\"]]\nB\n[[/code]]",
        "some-page",
        None,
        Layout::Wikijump,
    );

    assert_eq!(html.matches("wj-code-panel").count(), 2, "{html}");
    assert!(!html.contains("wj-code-link"), "{html}");
}

#[test]
fn identical_duplicate_code_link_names_link_once() {
    let html = render_code_page(
        "[[code name=\"dup\"]]x[[/code]]\n[[code name=\"dup\"]]x[[/code]]",
        "some-page",
        None,
        Layout::Wikijump,
    );

    assert_eq!(html.matches("wj-code-panel").count(), 2, "{html}");
    assert_eq!(html.matches("wj-code-link").count(), 1, "{html}");
    assert!(
        html.contains(r#"href="/local--code/some-page/dup""#),
        "{html}",
    );
}

#[test]
fn linkfalse_nonowner_does_not_consume_owner_link() {
    let html = render_code_page(
        "[[footnote]]\n[[code name=\"dup\"]]\nA\n[[/code]]\n[[/footnote]]\n[[code name=\"dup\" link=\"false\"]]\nA\n[[/code]]",
        "some-page",
        None,
        Layout::Wikijump,
    );

    assert_eq!(html.matches("wj-code-panel").count(), 2, "{html}");
    assert_single_link_inside_footnote_list(&html);
}

fn named_code(contents: &'static str, name: &'static str) -> CodeBlock<'static> {
    CodeBlock {
        contents: Cow::Borrowed(contents),
        name: Some(Cow::Borrowed(name)),
        ..Default::default()
    }
}

#[test]
fn hand_built_tree_without_code_blocks_keeps_first_render_claim() {
    let info = page_info("some-page", None);
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let tree = SyntaxTree {
        elements: vec![
            Element::Code(Box::new(named_code("a", "dup"))),
            Element::Code(Box::new(named_code("b", "dup"))),
        ],
        ..Default::default()
    };

    let html = HtmlRender.render(&tree, &info, &settings).body;

    assert_eq!(html.matches("wj-code-link").count(), 1, "{html}");
    let link = html.find("wj-code-link").expect("one code link");
    let first_body = html.find("<code>a</code>").expect("first body");
    assert!(link < first_body, "{html}");
}

#[test]
fn code_block_identity_must_match_its_registry_entry() {
    let info = page_info("some-page", None);
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let block = named_code("a", "dup");
    let mut tree = SyntaxTree {
        elements: vec![Element::Code(Box::new(block.clone()))],
        code_blocks: vec![block],
        ..Default::default()
    };

    let html = HtmlRender.render(&tree, &info, &settings).body;
    assert_eq!(html.matches("wj-code-link").count(), 1, "{html}");

    tree.code_blocks[0].contents = Cow::Borrowed("elsewhere");
    let html = HtmlRender.render(&tree, &info, &settings).body;
    assert!(!html.contains("wj-code-link"), "{html}");
}

#[test]
fn legacy_code_block_has_no_native_link() {
    let html = render_code_page(
        "[[code name=\"alpha\"]]x[[/code]]",
        "some-page",
        None,
        Layout::Wikidot,
    );

    assert!(html.contains("<div class=\"code\">"), "{html}");
    assert!(!html.contains("wj-code-panel"), "{html}");
    assert!(!html.contains("wj-code-link"), "{html}");
}

#[test]
fn named_code_link_requires_a_page_slug() {
    let html = render_code_page(
        "[[code name=\"alpha\"]]x[[/code]]",
        "",
        None,
        Layout::Wikijump,
    );

    assert!(!html.contains("wj-code-link"), "{html}");
}

#[test]
fn named_code_link_is_suppressed_in_list_mode() {
    let html = render_code_page_in_mode(
        "[[code name=\"alpha\"]]x[[/code]]",
        "some-page",
        None,
        WikitextMode::List,
        Layout::Wikijump,
    );

    assert!(html.contains("wj-code-panel"), "{html}");
    assert!(!html.contains("wj-code-link"), "{html}");
}

#[test]
fn named_code_link_is_emitted_in_page_mode() {
    let html = render_code_page_in_mode(
        "[[code name=\"alpha\"]]x[[/code]]",
        "some-page",
        None,
        WikitextMode::Page,
        Layout::Wikijump,
    );

    assert!(
        html.contains(r#"href="/local--code/some-page/alpha""#),
        "{html}",
    );
}

struct NamedCodeIncluder;

impl<'t> Includer<'t> for NamedCodeIncluder {
    type Error = std::convert::Infallible;

    fn include_pages(
        &mut self,
        includes: &[IncludeRef<'t>],
    ) -> Result<Vec<FetchedPage<'t>>, Self::Error> {
        Ok(includes
            .iter()
            .map(|include| FetchedPage {
                page_ref: include.page_ref().clone(),
                content: Some(Cow::Borrowed("[[code name=\"inc\"]]x[[/code]]")),
            })
            .collect())
    }

    fn no_such_include(
        &mut self,
        page_ref: &PageRef,
    ) -> Result<Cow<'t, str>, Self::Error> {
        Ok(Cow::Owned(format!("<MISSING-PAGE {page_ref}>")))
    }
}

fn expand_named_code_include(source: &str) -> String {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let (expanded, pages) =
        ftml::include(source, &settings, NamedCodeIncluder, || unreachable!()).unwrap();
    assert_eq!(pages.len(), 1);
    expanded
}

#[test]
fn page_mode_include_keeps_named_code_link() {
    let source = expand_named_code_include("[[include component:code]]");
    let html = render_code_page_in_mode(
        &source,
        "some-page",
        None,
        WikitextMode::Page,
        Layout::Wikijump,
    );

    assert!(
        html.contains(r#"href="/local--code/some-page/inc""#),
        "{html}",
    );
}

#[test]
fn some_allowlist_suppresses_nonlisted_include_name() {
    let source = expand_named_code_include("[[include component:code]]");
    let allowed = HashSet::<String>::new();
    let html = render_code_page_with_allowlist(
        &source,
        "some-page",
        None,
        Layout::Wikijump,
        Some(&allowed),
    );

    assert!(html.contains("wj-code-panel"), "{html}");
    assert!(!html.contains("wj-code-link"), "{html}");
}

#[test]
fn some_allowlist_suppresses_collided_name_on_all_copies() {
    let included = expand_named_code_include("[[include component:code]]");
    let own_collision = "[[code name=\"inc\"]]own copy[[/code]]";
    let uncollided_own = "[[code name=\"own\"]]mine[[/code]]";
    let allowed = HashSet::from([String::from("own")]);

    for source in [
        format!("{included}\n{own_collision}\n{uncollided_own}"),
        format!("{own_collision}\n{included}\n{uncollided_own}"),
    ] {
        let html = render_code_page_with_allowlist(
            &source,
            "some-page",
            None,
            Layout::Wikijump,
            Some(&allowed),
        );

        assert_eq!(html.matches("wj-code-panel").count(), 3, "{html}");
        assert_eq!(html.matches("wj-code-link").count(), 1, "{html}");
        assert!(
            html.contains(r#"href="/local--code/some-page/own""#),
            "{html}",
        );
        assert!(
            !html.contains(r#"href="/local--code/some-page/inc""#),
            "{html}",
        );
    }
}

#[test]
fn none_allowlist_preserves_source_order_owner_linking() {
    let html = render_code_page_with_allowlist(
        "[[footnote]]\n[[code name=\"dup\"]]\nA\n[[/code]]\n[[/footnote]]\n[[code name=\"dup\"]]\nB\n[[/code]]",
        "some-page",
        None,
        Layout::Wikijump,
        None,
    );

    assert_eq!(html.matches("wj-code-panel").count(), 2, "{html}");
    assert_single_link_inside_footnote_list(&html);
}

#[test]
fn allowlist_does_not_override_list_mode_suppression() {
    let allowed = HashSet::from([String::from("alpha")]);
    let html = render_code_page_in_mode_with_allowlist(
        "[[code name=\"alpha\"]]x[[/code]]",
        "some-page",
        None,
        WikitextMode::List,
        Layout::Wikijump,
        Some(&allowed),
    );

    assert!(html.contains("wj-code-panel"), "{html}");
    assert!(!html.contains("wj-code-link"), "{html}");
}

#[test]
fn allowlist_does_not_override_owner_link_false() {
    let allowed = HashSet::from([String::from("dup")]);
    let html = render_code_page_with_allowlist(
        "[[footnote]]\n[[code name=\"dup\" link=\"false\"]]\nA\n[[/code]]\n[[/footnote]]\n[[code name=\"dup\"]]\nB\n[[/code]]",
        "some-page",
        None,
        Layout::Wikijump,
        Some(&allowed),
    );

    assert_eq!(html.matches("wj-code-panel").count(), 2, "{html}");
    assert!(!html.contains("wj-code-link"), "{html}");
}

#[test]
fn allowlist_matches_normalized_code_link_names() {
    let source = "[[code name=\"Alpha Block\"]]x[[/code]]";
    let normalized = HashSet::from([String::from("alpha-block")]);
    let html = render_code_page_with_allowlist(
        source,
        "some-page",
        None,
        Layout::Wikijump,
        Some(&normalized),
    );
    assert!(
        html.contains(r#"href="/local--code/some-page/alpha-block""#),
        "{html}",
    );

    let unnormalized = HashSet::from([String::from("Alpha Block")]);
    let html = render_code_page_with_allowlist(
        source,
        "some-page",
        None,
        Layout::Wikijump,
        Some(&unnormalized),
    );
    assert!(!html.contains("wj-code-link"), "{html}");
}

/// Refcorr183 (#409): consecutive spaces anywhere in `[[form]]` lines emit `&nbsp;&#32;`.
#[test]
fn wikidot_refcorr183_form_non_leading_consecutive_spaces() {
    let render = |source: &str| {
        let mut text = source.to_owned();
        ftml::preprocess(&mut text);
        let tokens = ftml::tokenize(&text);
        let page = dummy_page_info();
        let settings = ftml::settings::WikitextSettings::from_mode(
            ftml::settings::WikitextMode::Page,
            Layout::Wikidot,
        );
        let (tree, _) = ftml::parse(&tokens, &page, &settings).into();
        use ftml::render::Render;
        ftml::render::html::HtmlRender
            .render(&tree, &page, &settings)
            .body
    };
    for (source, expected) in [
        (
            "[[form]]\na:  b   c\n[[/form]]",
            "<p><span style=\"white-space: pre-wrap;\">[[form]]</span><br />\n<span style=\"white-space: pre-wrap;\">a:&nbsp;&#32;b&nbsp;&#32;&#32;c</span><br />\n<span style=\"white-space: pre-wrap;\">[[/form]]</span></p>",
        ),
        (
            "[[form]]  \nx: 1\n[[/form]]",
            "<p><span style=\"white-space: pre-wrap;\">[[form]]&nbsp;&#32;</span><br />\n<span style=\"white-space: pre-wrap;\">x:&#32;1</span><br />\n<span style=\"white-space: pre-wrap;\">[[/form]]</span></p>",
        ),
        (
            "[[form]]\na:    b     c   \n[[/form]]",
            "<p><span style=\"white-space: pre-wrap;\">[[form]]</span><br />\n<span style=\"white-space: pre-wrap;\">a:&nbsp;&#32;&nbsp;&#32;b&nbsp;&#32;&nbsp;&#32;&#32;c&nbsp;&#32;&#32;</span><br />\n<span style=\"white-space: pre-wrap;\">[[/form]]</span></p>",
        ),
        (
            "[[form]]\n  a: 1\n   b: 2\n    c: 3\n[[/form]]",
            "<p><span style=\"white-space: pre-wrap;\">[[form]]</span><br />\n<span style=\"white-space: pre-wrap;\">&nbsp;&#32;a:&#32;1</span><br />\n<span style=\"white-space: pre-wrap;\">&nbsp;&#32;&#32;b:&#32;2</span><br />\n<span style=\"white-space: pre-wrap;\">&nbsp;&#32;&nbsp;&#32;c:&#32;3</span><br />\n<span style=\"white-space: pre-wrap;\">[[/form]]</span></p>",
        ),
    ] {
        assert_eq!(render(source), expected, "{source:?}");
    }
}
