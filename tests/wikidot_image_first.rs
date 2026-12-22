use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::{PageExistenceResolver, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

struct CurrentImages(Vec<String>);

impl PageExistenceResolver for CurrentImages {
    fn current_page_images(&self) -> Option<&[String]> {
        Some(&self.0)
    }

    fn page_exists(&self, _: &str, _: &str) -> bool {
        false
    }
}

fn render(page: &'static str, source: &str, files: &[&str]) -> String {
    render_with_local_paths(page, source, files, true)
}

fn render_with_local_paths(
    page: &'static str,
    source: &str,
    files: &[&str],
    allow_local_paths: bool,
) -> String {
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
    let mut settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    settings.allow_local_paths = allow_local_paths;
    let mut source = source.to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = ftml::tokenize(&source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    assert!(errors.is_empty(), "{source}: {errors:#?}");
    let images = CurrentImages(files.iter().map(|file| (*file).to_owned()).collect());
    HtmlRender
        .render_with_page_existence(&tree, &page_info, &settings, &images)
        .body
}

#[test]
fn first_attachment_matches_audit_probe_shapes() {
    let page = "syntax-differential";
    let files = ["exampleimage.jpg", "other.png"];
    assert_eq!(
        render(page, "[[image :first]]", &files),
        r#"<img src="/local--files/syntax-differential/exampleimage.jpg" alt="exampleimage.jpg" class="image">"#,
    );
    assert_eq!(
        render(page, r#"[[image :first size="thumbnail"]]"#, &files),
        r#"<a href="/local--files/syntax-differential/exampleimage.jpg"><img src="/local--resized-images/syntax-differential/exampleimage.jpg/thumbnail.jpg" alt="exampleimage.jpg" class="image"></a>"#,
    );
}

#[test]
fn first_attachment_honours_explicit_sizes_and_link_overrides() {
    let page = "syntax-differential";
    let files = ["exampleimage.jpg", "other.png"];
    for size in ["square", "thumbnail", "small", "medium"] {
        let source = format!(r#"[[image :first size="{size}"]]"#);
        assert_eq!(
            render(page, &source, &files),
            format!(
                r#"<a href="/local--files/syntax-differential/exampleimage.jpg"><img src="/local--resized-images/syntax-differential/exampleimage.jpg/{size}.jpg" alt="exampleimage.jpg" class="image"></a>"#
            ),
            "{source}",
        );
    }
    for size in ["large", "original", "bogus", ""] {
        let source = format!(r#"[[image :first size="{size}"]]"#);
        assert_eq!(
            render(page, &source, &files),
            r#"<img src="/local--files/syntax-differential/exampleimage.jpg" alt="exampleimage.jpg" class="image">"#,
            "{source}",
        );
    }
    assert_eq!(
        render(
            page,
            r#"[[image :first size="thumbnail" link="http://example.com"]]"#,
            &files,
        ),
        r#"<a href="http://example.com"><img src="/local--resized-images/syntax-differential/exampleimage.jpg/thumbnail.jpg" alt="exampleimage.jpg" class="image"></a>"#,
    );
    assert_eq!(
        render(
            page,
            r#"[[image :first size="thumbnail" link="*http://example.com"]]"#,
            &files,
        ),
        r#"<a href="http://example.com" target="_blank"><img src="/local--resized-images/syntax-differential/exampleimage.jpg/thumbnail.jpg" alt="exampleimage.jpg" class="image"></a>"#,
    );
    assert_eq!(
        render(
            page,
            r#"[[image :first link="http://example.com"]]"#,
            &files,
        ),
        r#"<a href="http://example.com"><img src="/local--files/syntax-differential/exampleimage.jpg" alt="exampleimage.jpg" class="image"></a>"#,
    );
    assert_eq!(
        render(
            page,
            r#"[[image :first size="thumbnail" alt="A" width="50px" title="T"]]"#,
            &files,
        ),
        r#"<a href="/local--files/syntax-differential/exampleimage.jpg"><img src="/local--resized-images/syntax-differential/exampleimage.jpg/thumbnail.jpg" title="T" alt="A" width="50px" class="image"></a>"#,
    );
}

#[test]
fn first_attachment_uses_the_file_type_default_before_resizing() {
    let page = "syntax-differential";
    for file in ["exampleimage.png", "exampleimage.JPG", "exampleimage.gif"] {
        assert_eq!(
            render(page, "[[image :first]]", &[file, "other.png"]),
            format!(
                r#"<img src="/local--files/syntax-differential/{file}" alt="{file}" class="image">"#
            ),
            "{file}",
        );
    }
    for file in ["exampleimage.jpeg", "exampleimage.webp", "exampleimage.svg"] {
        assert_eq!(
            render(page, "[[image :first]]", &[file, "other.png"]),
            format!(
                r#"<a href="/local--files/syntax-differential/{file}"><img src="/local--resized-images/syntax-differential/{file}/medium.jpg" alt="{file}" class="image"></a>"#
            ),
            "{file}",
        );
    }
    assert_eq!(
        render(
            page,
            r#"[[image :first size="thumbnail"]]"#,
            &["exampleimage.pdf"]
        ),
        r#"<a href="/local--files/syntax-differential/exampleimage.pdf"><img src="/local--resized-images/syntax-differential/exampleimage.pdf/thumbnail.jpg" alt="exampleimage.pdf" class="image"></a>"#,
    );
}

#[test]
fn first_attachment_renders_nothing_without_attachment_files() {
    let page = "syntax-differential";
    assert_eq!(render(page, "[[image :first]]", &[]), "");
    assert_eq!(
        render(page, r#"[[image :first size="thumbnail"]]"#, &[]),
        "",
    );
    assert_eq!(
        render_with_local_paths(
            page,
            r#"[[image :first size="thumbnail"]]"#,
            &["exampleimage.jpg"],
            false,
        ),
        "",
    );
}
