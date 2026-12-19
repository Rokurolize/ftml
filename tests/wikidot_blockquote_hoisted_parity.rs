use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::Render;
use ftml::render::html::HtmlRender;
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

fn render_fixture(unit: &str, input: &str) -> String {
    let page_info = PageInfo {
        page: Cow::Owned(format!("page-blockquote-{unit}")),
        category: Some(Cow::Borrowed("test")),
        site: Cow::Borrowed("ast-test"),
        title: Cow::Owned(format!("Test blockquote/{unit}")),
        alt_title: None,
        score: ScoreValue::Integer(10),
        tags: vec![Cow::Borrowed("fruit"), Cow::Borrowed("component")],
        language: Cow::Borrowed("default"),
    };
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut text = input.to_owned();
    ftml::preprocess_for_layout(&mut text, settings.layout);
    let tokenization = ftml::tokenize(&text);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

fn check_fixture(unit: &str, input: &str, expected: &str) {
    assert_eq!(render_fixture(unit, input), expected, "fixture {unit}");
}

#[test]
fn wikidot_blockquote_hoisted_and_headless_fixtures() {
    check_fixture(
        r#"hoisted-list-keeps-row-break"#,
        r#"> a
> [[ul]]
[[li]]u[[/li]]
[[/ul]]"#,
        r#"<blockquote>a<br /></blockquote><ul>
<li>u</li>
</ul><br />
"#,
    );
    check_fixture(
        r#"hoisted-lists-keep-quote-break"#,
        r#"> [[ul]]
[[li]]u[[/li]]
[[/ul]]
> [[ul]]
[[li]]u[[/li]]
[[/ul]]"#,
        r#"<ul>
<li>u</li>
</ul><br />
<ul>
<li>u</li>
</ul><br />
"#,
    );
    check_fixture(
        r#"list-headless-unquoted-empty"#,
        r#"> [[ul]]
[[/ul]]"#,
        r#"<br />
"#,
    );
    check_fixture(
        r#"list-headless-unquoted-text"#,
        r#"> [[ul]]
x
[[/ul]]"#,
        r#"x<br />
"#,
    );
    check_fixture(
        r#"list-headless-unquoted-two-lines-list-follower"#,
        r#"> [[ul]]
x
y
[[/ul]]
* a"#,
        r#"<p>x<br />
y</p><ul>
<li>a</li>
</ul>"#,
    );
    check_fixture(
        r#"list-evaporates-before-li-head-text-quoted"#,
        r#"> [[ul]]
x
> [[li]]u
> [[/ul]]"#,
        r#"<p>x</p><blockquote>[[li]]u<br /></blockquote>"#,
    );
    check_fixture(
        r#"list-evaporates-before-li-head-text-unquoted"#,
        r#"> [[ul]]
x
> [[li]]u
[[/ul]]"#,
        r#"<p>x</p><blockquote><p>[[li]]u</p></blockquote><br />
"#,
    );
    check_fixture(
        r#"list-item-bare-text-merges-after-unquoted-close"#,
        r#"> [[ul]]
> [[li]]u
x
[[/li]]
w
> [[/ul]]"#,
        r#"<blockquote><ul>
<li>u</li>
</ul></blockquote><p>x<br />
w</p><blockquote><br /></blockquote>"#,
    );
    check_fixture(
        r#"list-item-bare-text-unquoted-close-quoted"#,
        r#"> [[ul]]
> [[li]]u
x
[[/li]]
> [[/ul]]"#,
        r#"<blockquote><ul>
<li>u</li>
</ul></blockquote>
x<br />
<blockquote><br /></blockquote>"#,
    );
    check_fixture(
        r#"list-item-blank-li-close-list-quoted"#,
        r#"> [[ul]]
> [[li]]u

[[/li]]
> [[/ul]]"#,
        r#"<blockquote><ul>
<li>u</li>
</ul></blockquote><blockquote><br /></blockquote>"#,
    );
}
