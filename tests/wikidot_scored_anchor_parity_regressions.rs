use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::Render;
use ftml::render::html::HtmlRender;
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

fn render_wikidot(wikitext: &str) -> String {
    let mut text = wikitext.to_owned();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    ftml::preprocess_for_layout(&mut text, settings.layout);
    let tokens = ftml::tokenize(&text);
    let page_info = PageInfo {
        page: Cow::Borrowed("scored-anchor-parity"),
        category: None,
        site: Cow::Borrowed("scp-wiki"),
        title: Cow::Borrowed("Scored anchor parity"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    };
    let (tree, _errors) = ftml::parse(&tokens, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn wikidot_refcorr286_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc286-01",
            "> [[a_ href=\"/b2\"]]a1\n>> a2[[/a]]",
            "<blockquote><a href=\"/b2\">a1</a><blockquote>a2</blockquote></blockquote>",
        ),
        (
            "rc286-02",
            "> [[a_ href=\"/b2\"]]a1\n>> a2[[/a]]\n> tail",
            "<blockquote><a href=\"/b2\">a1</a><blockquote>a2</blockquote><p>tail</p></blockquote>",
        ),
        (
            "rc286-03",
            ">> [[a_ href=\"/b2\"]]a1\n> a2[[/a]]",
            "<blockquote><blockquote><a href=\"/b2\">a1</a></blockquote><a href=\"/b2\">a2</a></blockquote>",
        ),
        (
            "rc286-04",
            "> [[a_ href=\"/b2\"]]a1\n>>> a2[[/a]]",
            "<blockquote><a href=\"/b2\">a1</a><blockquote><blockquote>a2</blockquote></blockquote></blockquote>",
        ),
        (
            "rc286-05",
            "> pre [[a_ href=\"/b2\"]]a1\n>> a2[[/a]]",
            "<blockquote><p>pre <a href=\"/b2\">a1</a></p><blockquote><a href=\"/b2\">a2</a></blockquote></blockquote>",
        ),
        (
            "rc286-06",
            "> [[a href=\"/b2\"]]a1\n>> a2[[/a]]",
            "<blockquote><p><a href=\"/b2\">a1</a></p><blockquote><a href=\"/b2\"></a><p>a2</p></blockquote></blockquote>",
        ),
        (
            "rc286-07",
            "> [[span_]]s1\n>> s2[[/span]]",
            "<blockquote><span>s1</span><blockquote><span>s2</span></blockquote></blockquote>",
        ),
        (
            "rc286-08",
            "[[a_ href=\"/e7\"]]pre\n> q1[[/a]]\nafter",
            "<p><a href=\"/e7\">pre</a></p><blockquote><a href=\"/e7\">q1</a></blockquote><p>after</p>",
        ),
        (
            "rc286-09",
            "[[a_ href=\"/e7\"]]pre\n> inside-q1\n> inside-q2[[/a]]\nafter",
            "<p><a href=\"/e7\">pre</a></p><blockquote><a href=\"/e7\">inside-q1<br />\ninside-q2</a></blockquote><p>after</p>",
        ),
        (
            "rc286-10",
            "[[a_ href=\"/e7\"]]pre\n>> q1[[/a]]\nafter",
            "<p><a href=\"/e7\">pre</a></p><blockquote><a href=\"/e7\"></a><blockquote>q1</blockquote></blockquote><p>after</p>",
        ),
        (
            "rc286-11",
            "[[a_ href=\"/e7\"]]pre\n> q1[[/a]]\n\nafter",
            "<p><a href=\"/e7\">pre</a></p><blockquote><a href=\"/e7\">q1</a></blockquote><p>after</p>",
        ),
        (
            "rc286-12",
            "[[a_ href=\"/e7\"]]pre\n> q1[[/a]]\n> q2\nafter",
            "<p><a href=\"/e7\">pre</a></p><blockquote><a href=\"/e7\"></a><p>q1q2</p></blockquote><p>after</p>",
        ),
        (
            "rc286-13",
            "[[a href=\"/e7\"]]pre\n> q1[[/a]]\nafter",
            "<p><a href=\"/e7\">pre</a></p><blockquote><a href=\"/e7\"></a><p>q1</p></blockquote><p>after</p>",
        ),
        (
            "rc286-14",
            "[[a_ href=\"/e7\"]]\n> q1\n[[/a]]\n\nafter",
            "<a href=\"/e7\"></a><blockquote><p>q1</p></blockquote>\nafter",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr288_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc288-01",
            ">> [[a_ href=\"/a2\"]]d2\n> d1[[/a]]\n> tail",
            "<blockquote><blockquote><a href=\"/a2\">d2</a></blockquote><a href=\"/a2\"></a><p>d1tail</p></blockquote>",
        ),
        (
            "rc288-02",
            ">>> [[a_ href=\"/a2\"]]d3\n>> d2[[/a]]\n>> tail",
            "<blockquote><blockquote><blockquote><a href=\"/a2\">d3</a></blockquote><a href=\"/a2\"></a><p>d2tail</p></blockquote></blockquote>",
        ),
        (
            "rc288-03",
            "> [[a_ href=\"/a2\"]]d1\n>> d2[[/a]]\n>> tail",
            "<blockquote><a href=\"/a2\">d1</a><blockquote><p>d2tail</p></blockquote></blockquote>",
        ),
        (
            "rc288-04",
            ">> [[a_ href=\"/a2\"]]d2\n> d1[[/a]]\n> tail\nafter",
            "<blockquote><blockquote><a href=\"/a2\">d2</a></blockquote><a href=\"/a2\"></a><p>d1tail</p></blockquote><p>after</p>",
        ),
        (
            "rc288-05",
            ">> [[a href=\"/a2\"]]d2\n> d1[[/a]]\n> tail",
            "<blockquote><blockquote><p><a href=\"/a2\">d2</a></p></blockquote><p><a href=\"/a2\">d1</a><br />\ntail</p></blockquote>",
        ),
        (
            "rc288-06",
            "> [[a_ href=\"/a7a\"]]x1[[/a]] [[a_ href=\"/a7b\"]]x2\n>> x3[[/a]]",
            "<blockquote><a href=\"/a7a\">x1</a> <a href=\"/a7b\">x2</a><blockquote>x3</blockquote></blockquote>",
        ),
        (
            "rc288-07",
            "> [[a_ href=\"/a7a\"]]x1[[/a]] [[a_ href=\"/a7b\"]]x2\n>> x3[[/a]]\n> tail",
            "<blockquote><a href=\"/a7a\">x1</a> <a href=\"/a7b\">x2</a><blockquote>x3</blockquote><p>tail</p></blockquote>",
        ),
        (
            "rc288-08",
            ">> [[a_ href=\"/a7a\"]]x1[[/a]] [[a_ href=\"/a7b\"]]x2\n> x3[[/a]]",
            "<blockquote><blockquote><a href=\"/a7a\">x1</a> <a href=\"/a7b\">x2</a></blockquote><a href=\"/a7b\">x3</a></blockquote>",
        ),
        (
            "rc288-09",
            "> [[a href=\"/a7a\"]]x1[[/a]] [[a_ href=\"/a7b\"]]x2\n>> x3[[/a]]",
            "<blockquote><p><a href=\"/a7a\">x1</a> <a href=\"/a7b\">x2</a></p><blockquote><a href=\"/a7b\">x3</a></blockquote></blockquote>",
        ),
        (
            "rc288-10",
            "* [[span_]]i1\n> q1[[/span]]\nafter",
            "<ul>\n<li><span>i1</span></li>\n</ul><blockquote><span>q1</span></blockquote><p>after</p>",
        ),
        (
            "rc288-11",
            "# [[span_]]i1\n> q1[[/span]]\nafter",
            "<ol>\n<li><span>i1</span></li>\n</ol><blockquote><span>q1</span></blockquote><p>after</p>",
        ),
        (
            "rc288-12",
            ": t1 : [[span_]]v1\n> q1[[/span]]\nafter",
            "<dl>\n<dt>t1</dt>\n<dd><span>v1</span></dd>\n</dl>\n<blockquote><span>q1</span></blockquote><p>after</p>",
        ),
        (
            "rc288-13",
            "* [[span_]]i1\n>> q1[[/span]]\nafter",
            "<ul>\n<li><span>i1</span></li>\n</ul><blockquote><blockquote><span>q1</span></blockquote></blockquote><p>after</p>",
        ),
        (
            "rc288-14",
            "* [[span]]i1\n> q1[[/span]]\nafter",
            "<ul>\n<li><span>i1</span></li>\n</ul><blockquote><p><span>q1</span></p></blockquote><p>after</p>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr293_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc293-01",
            ">>> [[a_ href=\"/m1\"]]d3\n> d1\n>> d2[[/a]]\n>> tail",
            "<blockquote><blockquote><blockquote><a href=\"/m1\">d3</a></blockquote><a href=\"/m1\"></a></blockquote><p><a href=\"/m1\">d1</a></p><blockquote><a href=\"/m1\"></a><p>d2tail</p></blockquote></blockquote>",
        ),
        (
            "rc293-02",
            ">>> [[a_ href=\"/m1\"]]d3\n>> d2\n> d1[[/a]]\n> tail",
            "<blockquote><blockquote><blockquote><a href=\"/m1\">d3</a></blockquote><a href=\"/m1\"></a><p>d2</p></blockquote><p>d1tail</p></blockquote>",
        ),
        (
            "rc293-03",
            ">>> [[a href=\"/m1\"]]d3\n> d1\n>> d2[[/a]]\n>> tail",
            "<blockquote><blockquote><blockquote><p><a href=\"/m1\">d3</a></p></blockquote></blockquote><p><a href=\"/m1\">d1</a></p><blockquote><a href=\"/m1\"></a><p>d2<br />\ntail</p></blockquote></blockquote>",
        ),
        (
            "rc293-04",
            "[[collapsible show=\"S\" hide=\"H\"]]\n[[a_ href=\"/m4\"]]c1\n> q1[[/a]]\n[[/collapsible]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></div><div class=\"collapsible-block-content\"><p><a href=\"/m4\">c1</a></p><blockquote><a href=\"/m4\">q1</a></blockquote></div></div></div>",
        ),
        (
            "rc293-05",
            "[[div]]\n[[a_ href=\"/m4\"]]c1\n> q1[[/a]]\n[[/div]]",
            "<p>[[div]]<a href=\"/m4\">c1</a></p><blockquote><a href=\"/m4\">q1</a></blockquote><p>[[/div]]</p>",
        ),
        (
            "rc293-06",
            "[[=]]\n[[a_ href=\"/m4\"]]c1\n> q1[[/a]]\n[[/=]]",
            "<p>[[=]]<a href=\"/m4\">c1</a></p><blockquote><a href=\"/m4\">q1</a></blockquote><p>[[/=]]</p>",
        ),
        (
            "rc293-07",
            "[[collapsible show=\"S\" hide=\"H\"]]\n[[a_ href=\"/m4\"]]c1[[/a]]\n[[/collapsible]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></div><div class=\"collapsible-block-content\"><p><a href=\"/m4\">c1</a></p></div></div></div>",
        ),
        (
            "rc293-08",
            ">> [[a_ href=\"/a1\"]]d2 _\n> d1[[/a]]\n> tail",
            "<blockquote><blockquote><a href=\"/a1\">d2<br /></a></blockquote><a href=\"/a1\"></a><p>d1tail</p></blockquote>",
        ),
        (
            "rc293-09",
            ">>> [[a_ href=\"/a1\"]]d3 _\n>> d2[[/a]]\n>> tail",
            "<blockquote><blockquote><blockquote><a href=\"/a1\">d3<br /></a></blockquote><a href=\"/a1\"></a><p>d2tail</p></blockquote></blockquote>",
        ),
        (
            "rc293-10",
            ">> [[a href=\"/a1\"]]d2 _\n> d1[[/a]]\n> tail",
            "<blockquote><blockquote><p><a href=\"/a1\">d2<br /></a></p><a href=\"/a1\"></a></blockquote><p><a href=\"/a1\">d1</a><br />\ntail</p></blockquote>",
        ),
        (
            "rc293-11",
            "> [[a_ href=\"/a1\"]]x1[[/a]] plain\n> tail",
            "<blockquote><a href=\"/a1\">x1</a> plain<br />\ntail</blockquote>",
        ),
        (
            "rc293-12",
            "> [[a_ href=\"/a1\"]]x1[[/a]][[/a]] [[span_]]s1[[/span]][[/span]]\n> tail",
            "<blockquote><a href=\"/a1\">x1</a>[[/a]] <span>s1</span>[[/span]]<br />\ntail</blockquote>",
        ),
        (
            "rc293-13",
            ">> [[a_ href=\"/a1\"]]x1[[/a]] plain\n>> tail",
            "<blockquote><blockquote><a href=\"/a1\">x1</a> plain<br />\ntail</blockquote></blockquote>",
        ),
        (
            "rc293-14",
            "> pre [[a_ href=\"/a1\"]]x1[[/a]] plain\n> tail",
            "<blockquote><p>pre <a href=\"/a1\">x1</a> plain<br />\ntail</p></blockquote>",
        ),
        (
            "rc293-15",
            ": t1 : [[div_]]\nbody\n[[/div]]\nafter",
            "<dl>\n<dt>t1</dt>\n<dd><div>body</div></dd>\n</dl>\n<p>after</p>",
        ),
        (
            "rc293-16",
            "[[div_]]\nbody\n[[/div]]\nafter",
            "<div>body</div><br />\nafter",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr302_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc302-01",
            "[[div]]\n[[a_ href=\"https://example.com\"]]\nbar\n[[a_ href=\"https://example.com\"]]baz[[/a]]\n[[/a]]\n[[/div]]",
            "<p>[[div]]<a href=\"https://example.com\">bar</a><a href=\"https://example.com\">baz</a>[[/div]]</p>",
        ),
        (
            "rc302-02",
            "[[a_ href=\"https://example.com\"]]\nfoo\n[[/a]]\n[[div]]\n[[a_ href=\"https://example.com\"]]\nbar\n[[a_ href=\"https://example.com\"]]baz[[/a]]\n[[/a]]\n[[/div]]",
            "<p><a href=\"https://example.com\">foo</a>[[div]]<a href=\"https://example.com\">bar</a><a href=\"https://example.com\">baz</a>[[/div]]</p>",
        ),
        (
            "rc302-03",
            "[[a_ href=\"https://example.com\"]]\n[!-- c --]\n@@raw@@\n[[/a]]\n[[div]]\n[[a_ href=\"https://example.com\"]]\n**bold**\n[[a_ href=\"https://example.com\"]]slnk[[/a]]\n[[/a]]\n[[/div]]\n[[table]][[row]][[cell]]\n[[note]]\n* **bold**\n * [[size 120%]]sz[[/size]]\n[[/note]]\n[[/cell]][[/row]][[/table]] _\n[[>]]\n~~~~<\n[[/>]]",
            "<p><a href=\"https://example.com\"><span style=\"white-space: pre-wrap;\">raw</span></a>[[div]]<a href=\"https://example.com\"><strong>bold</strong></a><a href=\"https://example.com\">slnk</a>[[/div]]</p><table>\n<tr>\n<td><div class=\"wiki-note\"><ul>\n<li><strong>bold</strong>\n<ul>\n<li><span style=\"font-size:120%;\">sz</span></li>\n</ul>\n</li>\n</ul></div></td>\n</tr>\n</table><p><br />\n[[&gt;]]</p><div style=\"clear:left; height: 0px; font-size: 1px\"></div><p>[[/&gt;]]</p>",
        ),
        (
            "rc302-04",
            "[[a_ href=\"https://example.com\"]]\nfoo\n[[/a]]\n[[div]]\nbar\n[[/div]]",
            "<a href=\"https://example.com\">foo</a><div><p>bar</p></div>",
        ),
        (
            "rc302-05",
            "# x\n[[a_ href=\"https://example.com\"]]\n[[a href=\"https://example.com\"]]lnk[[/a]]\nbar\n[[/a]]\nafter",
            "<ol>\n<li>x<a href=\"https://example.com\"></a><a href=\"https://example.com\">lnk</a>bar</li>\n</ol><p><br />\nafter</p>",
        ),
        (
            "rc302-06",
            "* x\n[[a_ href=\"https://example.com\"]]\n[[a href=\"https://example.com\"]]lnk[[/a]]\nbar\n[[/a]]\nafter",
            "<ul>\n<li>x<a href=\"https://example.com\"></a><a href=\"https://example.com\">lnk</a>bar</li>\n</ul><p><br />\nafter</p>",
        ),
        (
            "rc302-07",
            "# [[a_ href=\"https://example.com\"]]slnk[[/a]]\n# {{tt}}\\\n~~~~>\\\n[[=]]\n[[a_ href=\"https://example.com\"]]\n[[a href=\"https://example.com\"]]lnk[[/a]]\n**bold**\n[[/a]]\n[[/=]] _\n: t1 : beta\n\n[[span_]]\n[[span_]]ssp[[/span]]\n[[/span]]",
            "<ol>\n<li><a href=\"https://example.com\">slnk</a># <tt>tt</tt>~~~~&gt;[[=]]<a href=\"https://example.com\"></a><a href=\"https://example.com\">lnk</a><strong>bold</strong></li>\n</ol><br />\n[[/=]]<br />\n: t1 : beta<span><span>ssp</span></span>",
        ),
        (
            "rc302-08",
            "x\n[[a_ href=\"https://example.com\"]]\n[[a href=\"https://example.com\"]]lnk[[/a]]\nbar\n[[/a]]\nafter",
            "<p>x<a href=\"https://example.com\"></a><a href=\"https://example.com\">lnk</a>bar<br />\n<br />\nafter</p>",
        ),
        (
            "rc302-09",
            "[[a href=\"https://example.com\"]]unclosed\n[[a_ href=\"https://example.com\"]]\n[[a href=\"https://example.com\"]]lnk[[/a]]\nalpha\n[[/a]]",
            "<a href=\"https://example.com\">unclosed</a><a href=\"https://example.com\">[[a href=&quot;</a><a href=\"https://example.com\">https://example.com</a>&quot;]]lnk<br />\nalpha",
        ),
        (
            "rc302-10",
            "[[table]][[row]][[cell]]\n[[a href=\"https://example.com\"]]unclosed\n[[/cell]][[/row]][[/table]]\n[[a_ href=\"https://example.com\"]]\n[[a href=\"https://example.com\"]]lnk[[/a]]\nalpha\n[[/a]]",
            "<table>\n<tr>\n<td><a href=\"https://example.com\">unclosed</a></td>\n</tr>\n</table><a href=\"https://example.com\">[[a href=&quot;</a><a href=\"https://example.com\">https://example.com</a>&quot;]]lnk<br />\nalpha",
        ),
        (
            "rc302-11",
            "[[table]][[row]][[cell]]\n[[a href=\"https://example.com\"]]unclosed a [[span_]]ssp[[/span]]\n[[/cell]][[/row]][[/table]]\\\n[[a_ href=\"https://example.com\"]]\n[[a href=\"https://example.com\"]]lnk[[/a]]\nalpha\n[[/a]]\n[[=]]\n----\n[[/=]] _\n~~~~\nbeta[[a href=\"https://example.com\"]]lnk[[/a]]\n[!-- c --]",
            "<table>\n<tr>\n<td><a href=\"https://example.com\">unclosed a <span>ssp</span></a></td>\n</tr>\n</table><p><a href=\"https://example.com\">[[a href=&quot;</a><a href=\"https://example.com\">https://example.com</a>&quot;]]lnk<br />\nalpha[[=]]</p><hr><p>[[/=]]<br /></p><div style=\"clear:both; height: 0px; font-size: 1px\"></div><p>beta<a href=\"https://example.com\">lnk</a></p>",
        ),
        (
            "rc302-12",
            "[[a href=\"https://example.com\"]]outer\n[[a_ href=\"https://example.com\"]]\ninner[[/a]]\nalpha\n[[/a]]",
            "<a href=\"https://example.com\">outer</a><a href=\"https://example.com\">inner</a><br />\nalpha",
        ),
        (
            "rc302-13",
            "# bar\n# [[span_]]baz[[/span]]",
            "# bar<br />\n# <span>baz</span>",
        ),
        ("rc302-14", "* [[span_]]x[[/span]]", "* <span>x</span>"),
        (
            "rc302-15",
            ": **t2** : @<raw2>@\\\n[[div]]\n* {{tt}}\n# [[a_ href=\"https://example.com\"]]slnk[[/a]]\n[[/div]] _\n##red|unclosed color [[a_ href=\"https://example.com\"]]slnk[[/a]]\n\n[[=]]\n[[span_]]\n**bold**\n@@raw@@\n[[/span]]\n[[/=]]\n\n# [[span]]sp[[/span]]\n# [[span_]]ssp[[/span]]",
            "<dl>\n<dt><strong>t2</strong></dt>\n<dd><span style=\"white-space: pre-wrap;\">raw2</span></dd>\n</dl>\n<ul>\n<li><tt>tt</tt></li>\n</ul><ol>\n<li><a href=\"https://example.com\">slnk</a></li>\n</ol><br />\n##red|unclosed color <a href=\"https://example.com\">slnk</a>[[=]]<span><strong>bold</strong><br />\n<span style=\"white-space: pre-wrap;\">raw</span></span>[[/=]]# <span>sp</span><br />\n# <span>ssp</span>",
        ),
        (
            "rc302-16",
            "> # [[span_]]x[[/span]]\n\n# [[span_]]a[[/span]]\n# b",
            "<blockquote><ol>\n<li><span>x</span></li>\n</ol></blockquote><ol>\n<li><span>a</span># b</li>\n</ol>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}
