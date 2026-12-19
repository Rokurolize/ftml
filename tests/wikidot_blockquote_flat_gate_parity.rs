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
fn wikidot_blockquote_flat_close_and_virtual_gate_fixtures() {
    check_fixture(
        r#"blank-row-restarts-after-flat-close"#,
        r#"> [[=]]
> + H
> [[/=]]
> 
> //x//"#,
        r#"<blockquote><div style="text-align: center;"><h1 id="toc0"><span>H</span></h1></div><p><em>x</em></p></blockquote>"#,
    );
    check_fixture(
        r#"collapsible-quote-line-empty-body"#,
        r#"> [[collapsible]][[/collapsible]]"#,
        r#"<blockquote><div class="collapsible-block"><div class="collapsible-block-folded"><a class="collapsible-block-link" href="javascript:;">+&nbsp;show&nbsp;block</a></div><div class="collapsible-block-unfolded" style="display:none"><div class="collapsible-block-unfolded-link"><a class="collapsible-block-link" href="javascript:;">–&nbsp;hide&nbsp;block</a></div><div class="collapsible-block-content"></div></div></div></blockquote>"#,
    );
    check_fixture(
        r#"collapsible-quote-line-inline-body"#,
        r#"> [[collapsible]]x[[/collapsible]]"#,
        r#"<blockquote><div class="collapsible-block"><div class="collapsible-block-folded"><a class="collapsible-block-link" href="javascript:;">+&nbsp;show&nbsp;block</a></div><div class="collapsible-block-unfolded" style="display:none"><div class="collapsible-block-unfolded-link"><a class="collapsible-block-link" href="javascript:;">–&nbsp;hide&nbsp;block</a></div><div class="collapsible-block-content"><p>x</p></div></div></div></blockquote>"#,
    );
    check_fixture(
        r#"collapsible-quote-line-inline-body-multiline"#,
        r#"> [[collapsible show="S" hide="H"]] Line 1
> Line 2[[/collapsible]]"#,
        r#"<blockquote><div class="collapsible-block"><div class="collapsible-block-folded"><a class="collapsible-block-link" href="javascript:;">S</a></div><div class="collapsible-block-unfolded" style="display:none"><div class="collapsible-block-unfolded-link"><a class="collapsible-block-link" href="javascript:;">H</a></div><div class="collapsible-block-content"><p>Line 1<br />
Line 2</p></div></div></div></blockquote>"#,
    );
    check_fixture(
        r#"collapsible-tail-inline-body"#,
        r#"> [[collapsible]]x[[/collapsible]]y"#,
        r#"<blockquote><div class="collapsible-block"><div class="collapsible-block-folded"><a class="collapsible-block-link" href="javascript:;">+&nbsp;show&nbsp;block</a></div><div class="collapsible-block-unfolded" style="display:none"><div class="collapsible-block-unfolded-link"><a class="collapsible-block-link" href="javascript:;">–&nbsp;hide&nbsp;block</a></div><div class="collapsible-block-content"><p>x</p></div></div></div>
y</blockquote>"#,
    );
    check_fixture(
        r#"crossed-center-collapsible-quoted"#,
        r#"> [[=]]
> [[div class="a"]]
> x
> [[collapsible show="s" hide="h"]]
> [[/=]]
> [[div class="b"]]
> y
> [[/div]]
> [[/collapsible]]
> tail content
> [[/div]]"#,
        r#"<blockquote><div style="text-align: center;"><div class="a"><p>x</p><div class="collapsible-block"><div class="collapsible-block-folded"><a class="collapsible-block-link" href="javascript:;">s</a></div><div class="collapsible-block-unfolded" style="display:none"><div class="collapsible-block-unfolded-link"><a class="collapsible-block-link" href="javascript:;">h</a></div><div class="collapsible-block-content"></div><div class="b"><p>y</p></div></div></div></div><br />
tail content</div></blockquote>"#,
    );
    check_fixture(
        r#"hidden-gate-spaced-quote-forms"#,
        r#"[[iftags +zz-no-such-tag]]x[[/iftags]]>> z"#,
        r#"<blockquote><blockquote><p>z</p></blockquote></blockquote>"#,
    );
    check_fixture(
        r#"hidden-gate-tight-quote-after-newline-drops-line"#,
        r#"a
[[iftags +zz-no-such-tag]]x[[/iftags]]>>z"#,
        r#"<p>a</p>"#,
    );
    check_fixture(
        r#"hidden-gate-tight-quote-drops-line"#,
        r#"[[iftags +zz-no-such-tag]]x[[/iftags]]>>z"#,
        r#""#,
    );
    check_fixture(
        r#"iftags-kept-blank-line-new-run-shallower"#,
        r#">> [[iftags -zzz]]A

> B[[/iftags]]"#,
        r#"<blockquote><blockquote><p>A</p></blockquote></blockquote><blockquote><p>B</p></blockquote>"#,
    );
    check_fixture(
        r#"iftags-kept-deeper-row-first-segment-wraps"#,
        r#"> [[iftags -zzz]]A
>> B[[/iftags]]"#,
        r#"<blockquote><p>A</p><blockquote><p>B</p></blockquote></blockquote>"#,
    );
    check_fixture(
        r#"iftags-kept-depth-two-sibling-quote"#,
        r#">> [[iftags -zzz]]A

>> B[[/iftags]]"#,
        r#"<blockquote><blockquote><p>A</p></blockquote></blockquote><blockquote><blockquote><p>B</p></blockquote></blockquote>"#,
    );
    check_fixture(
        r#"iftags-kept-empty-first-segment-no-blockquote"#,
        r#"> [[iftags -zzz]]

B[[/iftags]]"#,
        r#"<p>B</p>"#,
    );
    check_fixture(
        r#"iftags-kept-empty-row-splits-paragraph"#,
        r#"> [[iftags -zzz]]A
> 
> B[[/iftags]]"#,
        r#"<blockquote><p>A</p><p>B</p></blockquote>"#,
    );
    check_fixture(
        r#"iftags-kept-escaped-quote-with-inner-break"#,
        r#"> [[iftags -zzz]]A

> B
> B2[[/iftags]]"#,
        r#"<blockquote><p>A</p></blockquote><blockquote><p>B<br />
B2</p></blockquote>"#,
    );
    check_fixture(
        r#"iftags-kept-escapes-after-break"#,
        r#"> [[iftags -zzz]]A

B[[/iftags]]"#,
        r#"<blockquote><p>A</p></blockquote><p>B</p>"#,
    );
    check_fixture(
        r#"iftags-kept-escapes-unquoted-continuation"#,
        r#"> [[iftags -zzz]]A
B[[/iftags]]"#,
        r#"<blockquote><p>A</p></blockquote><p>B</p>"#,
    );
    check_fixture(
        r#"iftags-kept-quoted-segment-becomes-sibling"#,
        r#"> [[iftags -zzz]]A

> B[[/iftags]]"#,
        r#"<blockquote><p>A</p></blockquote><blockquote><p>B</p></blockquote>"#,
    );
    check_fixture(
        r#"iftags-kept-rows-form-blockquote"#,
        r#"> [[iftags -zzz]]
> A
> [[/iftags]]"#,
        r#"<blockquote><p>A</p></blockquote>"#,
    );
    check_fixture(
        r#"iftags-kept-shallower-row-joins-run"#,
        r#">> [[iftags -zzz]]A
> B[[/iftags]]"#,
        r#"<blockquote><blockquote><p>A</p></blockquote><p>B</p></blockquote>"#,
    );
    check_fixture(
        r#"iftags-seam-line-start"#,
        r#"[[iftags -zzz]][[/iftags]]> quote
[[iftags +fruit]]shown[[/iftags]]> quote"#,
        r#"<blockquote><p>quote</p></blockquote><p>shown&gt; quote</p>"#,
    );
    check_fixture(
        r#"heading-collapsible-continuation-paragraph"#,
        r#"> + [[collapsible]]x[[/collapsible]]
> t"#,
        r#"<blockquote><h1 id="toc0"></h1><div class="collapsible-block"><div class="collapsible-block-folded"><h1 id="toc0"><a class="collapsible-block-link" href="javascript:;">+&nbsp;show&nbsp;block</a></h1><div class="collapsible-block-unfolded" style="display:none"><div class="collapsible-block-unfolded-link"><h1 id="toc0"><a class="collapsible-block-link" href="javascript:;">–&nbsp;hide&nbsp;block</a></h1><div class="collapsible-block-content"><h1 id="toc0"></h1></div></div></div></div></div><p><span>x</span></p><p>t</p></blockquote>"#,
    );
    check_fixture(
        r#"heading-collapsible-tail-bare"#,
        r#"> + [[collapsible]]x[[/collapsible]]y"#,
        r#"<blockquote><h1 id="toc0"></h1><div class="collapsible-block"><div class="collapsible-block-folded"><h1 id="toc0"><a class="collapsible-block-link" href="javascript:;">+&nbsp;show&nbsp;block</a></h1><div class="collapsible-block-unfolded" style="display:none"><div class="collapsible-block-unfolded-link"><h1 id="toc0"><a class="collapsible-block-link" href="javascript:;">–&nbsp;hide&nbsp;block</a></h1><div class="collapsible-block-content"><h1 id="toc0"></h1></div></div></div></div></div><p><span>x</span></p><span>y</span></blockquote>"#,
    );
}
