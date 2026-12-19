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
fn wikidot_blockquote_tail_row_fixtures() {
    check_fixture(
        r#"control-nel-footnote"#,
        r#"> [[footnote]][[/footnote]]"#,
        r#"<blockquote><p><sup class="footnoteref"><a id="footnoteref-1" href="javascript:;" class="footnoteref" onclick="WIKIDOT.page.utils.scrollToReference('footnote-1')">1</a></sup></p></blockquote><div class="footnotes-footer"><div class="title">Footnotes</div><div class="footnote-footer" id="footnote-1"><a href="javascript:;" onclick="WIKIDOT.page.utils.scrollToReference('footnoteref-1')">1</a>.</div></div>"#,
    );
    check_fixture(
        r#"list-closes-unquoted-blank-div-follows"#,
        r#"> [[ul]]
> [[li]]u
[[/li]]
[[/ul]]

[[div]]x[[/div]]"#,
        r#"<blockquote><ul>
<li>u</li>
</ul></blockquote><p><br />
[[div]]x[[/div]]</p>"#,
    );
    check_fixture(
        r#"list-closes-unquoted-blank-math-follows"#,
        r#"> [[ul]]
> [[li]]u
[[/li]]
[[/ul]]

[[math]]x[[/math]]"#,
        r#"<blockquote><ul>
<li>u</li>
</ul></blockquote><p><br />
[[math]]x[[/math]]</p>"#,
    );
    check_fixture(
        r#"list-closes-unquoted-blank-note-alone-follows"#,
        r#"> [[ul]]
> [[li]]u
[[/li]]
[[/ul]]

[[note]]
x
[[/note]]"#,
        r#"<blockquote><ul>
<li>u</li>
</ul></blockquote><div class="wiki-note"><p>x</p></div>"#,
    );
    check_fixture(
        r#"list-closes-unquoted-blank-raw-follows"#,
        r#"> [[ul]]
> [[li]]u
[[/li]]
[[/ul]]

[[raw]]x[[/raw]]"#,
        r#"<blockquote><ul>
<li>u</li>
</ul></blockquote><p><br />
[[raw]]x[[/raw]]</p>"#,
    );
    check_fixture(
        r#"list-closes-unquoted-blank-span-follows"#,
        r#"> [[ul]]
> [[li]]u
[[/li]]
[[/ul]]

[[span]]x[[/span]]"#,
        r#"<blockquote><ul>
<li>u</li>
</ul></blockquote><p><br />
<span>x</span></p>"#,
    );
    check_fixture(
        r#"list-closes-unquoted-blank-stray-closer-follows"#,
        r#"> [[ul]]
> [[li]]u
[[/li]]
[[/ul]]

[[/div]]"#,
        r#"<blockquote><ul>
<li>u</li>
</ul></blockquote><p><br />
[[/div]]</p>"#,
    );
    check_fixture(
        r#"list-closes-unquoted-blank-text-follows"#,
        r#"> [[ul]]
> [[li]]u
[[/li]]
[[/ul]]

x"#,
        r#"<blockquote><ul>
<li>u</li>
</ul></blockquote><p><br />
x</p>"#,
    );
    check_fixture(
        r#"list-closes-unquoted-quote-follows"#,
        r#"> [[ul]]
> [[li]]u
[[/li]]
[[/ul]]
> y"#,
        r#"<blockquote><ul>
<li>u</li>
</ul></blockquote><br />
<blockquote><p>y</p></blockquote>"#,
    );
    check_fixture(
        r#"list-closes-unquoted-text-follows"#,
        r#"> [[ul]]
> [[li]]u
[[/li]]
[[/ul]]
x"#,
        r#"<blockquote><ul>
<li>u</li>
</ul></blockquote><p>x</p>"#,
    );
    check_fixture(
        r#"list-degraded-blank-row"#,
        r#">> [[ul]]
>>> 
>> [[li]]u
>> [[/ul]]"#,
        r#"<blockquote><blockquote><ul>
<li style="list-style: none; display: inline">[[li]]u</li>
</ul><br /></blockquote></blockquote>"#,
    );
    check_fixture(
        r#"list-degraded-blank-rows-two"#,
        r#">> [[ul]]
>>> 
>>> 
>> [[li]]u
>> [[/ul]]"#,
        r#"<blockquote><blockquote><ul>
<li style="list-style: none; display: inline">[[li]]u</li>
</ul><br /></blockquote></blockquote>"#,
    );
    check_fixture(
        r#"list-degraded-deeper-blockquote-paragraph"#,
        r#">> [[ul]]
>>> y
>> [[li]]u
>> [[/ul]]"#,
        r#"<blockquote><blockquote><ul>
<li style="list-style: none; display: inline"><blockquote><p>y</p></blockquote>[[li]]u</li>
</ul><br /></blockquote></blockquote>"#,
    );
    check_fixture(
        r#"list-degraded-deeper-table"#,
        r#">> [[ul]]
>>> || a ||
>>> || b ||
>> [[li]]u
>> [[/ul]]"#,
        r#"<blockquote><blockquote><ul>
<li style="list-style: none; display: inline"><blockquote><table class="wiki-content-table">
<tr>
<td>a</td>
</tr>
<tr>
<td>b</td>
</tr>
</table></blockquote>[[li]]u</li>
</ul><br /></blockquote></blockquote>"#,
    );
    check_fixture(
        r#"list-degraded-text-then-blank"#,
        r#">> [[ul]]
>> t
>>> 
>> [[li]]u
>> [[/ul]]"#,
        r#"<blockquote><blockquote><ul>
<li style="list-style: none">t[[li]]u</li>
</ul><br /></blockquote></blockquote>"#,
    );
    check_fixture(
        r#"bq-span-crossed-bold-tail-break"#,
        r#"> [[span]]
> **a
> [[ul]]
> [[li]]b[[/li]]
> [[/ul]]
> b**
> [[/span]]"#,
        r#"<blockquote><p><span><br />
<strong>a<br /></strong></span></p><ul>
<li><span><strong>b</strong></span></li>
</ul><span><strong>b</strong><br /></span></blockquote>"#,
    );
    check_fixture(
        r#"bq-span-crossed-underline-tail-break"#,
        r#"> [[span]]
> __a
> [[ul]]
> [[li]]b[[/li]]
> [[/ul]]
> b__
> [[/span]]"#,
        r#"<blockquote><p><span><br />
<span style="text-decoration: underline;">a<br /></span></span></p><ul>
<li><span>b</span></li>
</ul><span>b</span><br /></blockquote>"#,
    );
    check_fixture(
        r#"bq-span-crossed-underline-tail-lead"#,
        r#"> [[span]]
> __a
> [[ul]]
> [[li]]b[[/li]]
> [[/ul]]
> b__
> z
> [[/span]]"#,
        r#"<blockquote><p><span><br />
<span style="text-decoration: underline;">a<br /></span></span></p><ul>
<li><span>b</span></li>
</ul><span>b</span><br />
z<br /></blockquote>"#,
    );
    check_fixture(
        r#"crossed-bold-cjk-tail-three-lines"#,
        r#"> **甲**https://a.com/
> **乙丙丁**[https://a.com b]
> 戊己"#,
        r#"<blockquote><p><strong>甲*<a href="https://a.com/" target="_blank">https://a.com/</a><br /></strong> 乙丙丁**<a href="https://a.com">b</a><br />
戊己</p></blockquote>"#,
    );
    check_fixture(
        r#"crossed-underline-after-list-cjk-tail"#,
        r#"> __a
> [[ul]]
> [[li]]b[[/li]]
> [[/ul]]
> __乙丙丁"#,
        r#"<blockquote><p><span style="text-decoration: underline;">a<br /></span></p><ul>
<li><span style="text-decoration: underline;">b</span></li>
</ul>
乙丙丁</blockquote>"#,
    );
}
