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
fn wikidot_refcorr303_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc303-01",
            "> [[a_ href=\"https://example.com\"]]\n> [[a href=\"https://example.com\"]]lnk[[/a]] x[[/a]]\n> [[/a]]\n> end",
            "<blockquote><a href=\"https://example.com\"></a><a href=\"https://example.com\">lnk</a> x<br />\n[[/a]]<br />\nend</blockquote>",
        ),
        (
            "rc303-02",
            ">> [[a_ href=\"https://example.com\"]]\n>> [[a href=\"https://example.com\"]]lnk[[/a]] [[*a_ href=\"https://example.com\"]]star[[/a]]\n>> [[/a]]\n>> end",
            "<blockquote><blockquote><a href=\"https://example.com\"></a><a href=\"https://example.com\">lnk</a> [[*a_ href=&quot;<a href=\"https://example.com\">https://example.com</a>&quot;]]star<br />\n[[/a]]<br />\nend</blockquote></blockquote>",
        ),
        (
            "rc303-03",
            "[[note]]\n[[note]]\n~~~~<\n[[/note]]\n[[/note]]\n\n[[=]]\n>> [[a_ href=\"https://example.com\"]]\n>> [[a href=\"https://example.com\"]]lnk[[/a]] [[*a_ href=\"https://example.com\"]]star[[/a]]\n>> [[/a]]\n>> @<raw2>@\n[[/=]]\n \n[[collapsible show=\"s\" hide=\"h\"]]\n[[span_]]ssp[[/span]]//ital//\n[[/collapsible]]",
            "<div class=\"wiki-note\"><p>[[note]]</p><div style=\"clear:left; height: 0px; font-size: 1px\"></div></div><br />\n[[/note]]\n<div style=\"text-align: center;\"><blockquote><blockquote><a href=\"https://example.com\"></a><a href=\"https://example.com\">lnk</a> [[*a_ href=&quot;<a href=\"https://example.com\">https://example.com</a>&quot;]]star<br />\n[[/a]]<br />\n<span style=\"white-space: pre-wrap;\">raw2</span></blockquote></blockquote></div><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">s</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">h</a></div><div class=\"collapsible-block-content\"><p><span>ssp</span><em>ital</em></p></div></div></div>",
        ),
        (
            "rc303-04",
            "> [[a_ href=\"https://example.com\"]]\n> [[a_ href=\"https://example.com\"]]lnk[[/a]]\n> [[/a]]\n> end",
            "<blockquote><a href=\"https://example.com\"></a><a href=\"https://example.com\">lnk</a>end</blockquote>",
        ),
        (
            "rc303-05",
            "[[a_ href=\"https://example.com\"]]\n> [[a href=\"https://example.com\"]]lnk[[/a]]\n[[/a]]",
            "<a href=\"https://example.com\"></a><blockquote><a href=\"https://example.com\">lnk</a></blockquote>",
        ),
        (
            "rc303-06",
            "foo\\\n[[div]]\n[[a_ href=\"https://example.com\"]]bar[[/a]]\n[[/div]]",
            "<p>foo[[div]]<a href=\"https://example.com\">bar</a>[[/div]]</p>",
        ),
        (
            "rc303-07",
            "[[div]]\nfoo\\\n[[div]]\n[[a_ href=\"https://example.com\"]]bar[[/a]]\n[[/div]]",
            "<div><p>foo[[div]]<a href=\"https://example.com\">bar</a></p></div>",
        ),
        (
            "rc303-08",
            "> @<raw2>@\\\n> **bold**\n> [[span_]]ssp[[/span]]\n>@@raw@@\n \n[[code]]\n[[div]]\n[[/code]] _\n[[a_ href=\"https://example.com\"]]\n[[size 120%]]sz[[/size]] @<raw2>@\n[[/a]]\n \n[[div]]\n~~~~>\\\n[[div]]\n[[a_ href=\"https://example.com\"]]\n##red|col## alpha\n[[/a]]\n[[/div]]",
            "<blockquote><span style=\"white-space: pre-wrap;\">raw2</span>&gt; <strong>bold</strong><span>ssp</span></blockquote><div class=\"code\">\n<pre><code>[[div]]</code></pre></div>\n<br />\n<a href=\"https://example.com\"><span style=\"font-size:120%;\">sz</span> <span style=\"white-space: pre-wrap;\">raw2</span></a>\n<div><p>~~~~&gt;[[div]]<a href=\"https://example.com\"><span style=\"color: red\">col</span> alpha</a></p></div>",
        ),
        (
            "rc303-09",
            "foo\\\n[[div]]\n[[span_]]bar[[/span]]\n[[/div]]\n\nbaz\\\n[[div]]\nunclosed",
            "<p>foo[[div]]<span>bar</span>[[/div]]</p><p>baz[[div]]<br />\nunclosed</p>",
        ),
        (
            "rc303-10",
            "foo\\\n[[div]]\nbar\n[[/div]]",
            "foo\n<div><p>bar</p></div>",
        ),
        (
            "rc303-11",
            "[[a href=\"https://example.com\"]]unclosed [[a_ href=\"https://example.com\"]]slnk[[/a]]\n\npara\n\n[[/a]]",
            "<p><a href=\"https://example.com\">unclosed</a> <a href=\"https://example.com\">slnk</a></p>\npara",
        ),
        (
            "rc303-12",
            "~~~~>\n \n[[a href=\"https://example.com\"]]unclosed a [[a_ href=\"https://example.com\"]]slnk[[/a]]\n\n: **t2** : alpha\n\n[[table]][[row]][[cell]]\n[[span_]]\n//ital// [[# a1]]\n[[/span]]\n[[/cell]][[/row]][[/table]]\n \n[[*a_ href=\"https://example.com\"]]\n[!-- c --]\n[[span_]]ssp[[/span]]\n[[/a]]",
            "<div style=\"clear:right; height: 0px; font-size: 1px\"></div><p><a href=\"https://example.com\">unclosed a</a> <a href=\"https://example.com\">slnk</a></p><dl>\n<dt><strong>t2</strong></dt>\n<dd>alpha</dd>\n</dl>\n<table>\n<tr>\n<td><span><em>ital</em> <a name=\"a1\"></a></span></td>\n</tr>\n</table>\n[[*a_ href=&quot;<a href=\"https://example.com\">https://example.com</a>&quot;]]<span>ssp</span>",
        ),
        (
            "rc303-13",
            "[[a href=\"https://example.com\"]]unclosed [[a_ href=\"https://example.com\"]]slnk[[/a]]\n\np1\n\np2\n\n[[/a]]",
            "<p><a href=\"https://example.com\">unclosed</a> <a href=\"https://example.com\">slnk</a></p><p>p1</p>\np2",
        ),
        (
            "rc303-14",
            "[[a href=\"https://example.com\"]]unclosed [[a_ href=\"https://example.com\"]]slnk[[/a]]\n\npara",
            "<p><a href=\"https://example.com\">unclosed [[a_ href=&quot;</a><a href=\"https://example.com\">https://example.com</a>&quot;]]slnk</p><p>para</p>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr328_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "rc328-01",
            ": t1 : [[a_]]x[[/a]]\n+* H\n: t2 : y",
            "<dl>\n<dt>t1</dt>\n<dd><a href=\"\">x</a><h1><span>H</span></h1></dd>\n<dt>t2</dt>\n<dd>y</dd>\n</dl>\n",
        ),
        (
            "rc328-02",
            ": t1 : [[a_ href=\"#a\"]]x[[/a]]\n++* H2",
            "<dl>\n<dt>t1</dt>\n<dd><a href=\"#a\">x</a><h2><span>H2</span></h2></dd>\n</dl>\n",
        ),
        (
            "rc328-03",
            ": t1 : [[a_]]x[[/a]]\n+* H1\n++* H2\n: t2 : y",
            "<dl>\n<dt>t1</dt>\n<dd><a href=\"\">x</a><h1><span>H1</span></h1></dd>\n</dl>\n<h2><span>H2</span></h2><dl>\n<dt>t2</dt>\n<dd>y</dd>\n</dl>\n",
        ),
        (
            "rc328-04",
            ": t1 : [[a]]x[[/a]]\n+* H\n: t2 : y",
            "<dl>\n<dt>t1</dt>\n<dd><a href=\"\">x</a></dd>\n</dl>\n<h1><span>H</span></h1><dl>\n<dt>t2</dt>\n<dd>y</dd>\n</dl>\n",
        ),
        (
            "rc328-05",
            ": t1 : [[a_]]x[[/a]]\n\n+* H\n: t2 : y",
            "<dl>\n<dt>t1</dt>\n<dd><a href=\"\">x</a><h1><span>H</span></h1></dd>\n<dt>t2</dt>\n<dd>y</dd>\n</dl>\n",
        ),
        (
            "rc328-06",
            "[[collapsible show=\"S\" hide=\"H\"]]\n++* Sub [[a_ href=\"#y\"]]lk_[[/a]]\n[[/collapsible]]",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></div><div class=\"collapsible-block-content\"><h2><span>Sub <a href=\"#y\">lk_</a></span></h2></div></div></div>",
        ),
        (
            "rc328-07",
            "[[note]]\n++* Sub [[a_ href=\"#y\"]]lk_[[/a]]\n[[/note]]",
            "<div class=\"wiki-note\"><h2><span>Sub <a href=\"#y\">lk_</a></span></h2></div>",
        ),
        (
            "rc328-08",
            "[[div class=\"box\"]]\n+* Head [[a_ href=\"#y\"]]lk_[[/a]]\n[[/div]]",
            "<div class=\"box\"><h1><span>Head <a href=\"#y\">lk_</a></span></h1></div>",
        ),
        (
            "rc328-09",
            "[[div_]]\n+* Head [[a_ href=\"#y\"]]lk_[[/a]]\n[[/div]]",
            "<div><h1><span>Head <a href=\"#y\">lk_</a></span></h1></div>",
        ),
        (
            "rc328-10",
            "[[tabview]]\n[[tab T1]]\n+* Head [[a_ href=\"#y\"]]lk_[[/a]]\n[[/tab]]\n[[/tabview]]",
            "<div id=\"wiki-tabview-cb1b29f812e5161287fa4c26392f9b9a\" class=\"yui-navset\"><ul class=\"yui-nav\"><li class=\"selected\"><a href=\"javascript:;\"><em>T1</em></a></li></ul><div class=\"yui-content\"><div id=\"wiki-tab-0-0\"><h1><span>Head <a href=\"#y\">lk_</a></span></h1></div></div></div>",
        ),
        (
            "rc328-11",
            "[[collapsible show=\"S\" hide=\"H\"]]\n+* H [[a_]]x[[/a]]\n[[/collapsible]]\nafter",
            "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></div><div class=\"collapsible-block-content\"><h1><span>H <a href=\"\">x</a></span></h1></div></div></div><br />\nafter",
        ),
        (
            "rc328-12",
            "[[note]]\n+* H [[a]]x[[/a]]\n[[/note]]",
            "<div class=\"wiki-note\"><h1><span>H <a href=\"\">x</a></span></h1></div>",
        ),
        (
            "rc328-13",
            ": t1 : [[a]][[a_]]x[[/a]]\n+* H[[/a]]\n: t2 : y",
            "<dl>\n<dt>t1</dt>\n<dd><a href=\"\"></a><a href=\"\">x</a></dd>\n</dl>\n<h1><span>H</span></h1><dl>\n<dt>t2</dt>\n<dd>y</dd>\n</dl>\n",
        ),
        (
            "rc328-14",
            "* item1 [[a]][[a_]]x[[/a]]\n+* H[[/a]]\n* item2",
            "<ul>\n<li>item1 <a href=\"\"></a><a href=\"\">x</a></li>\n</ul><h1><span>H</span></h1><ul>\n<li>item2</li>\n</ul>",
        ),
        (
            "rc328-15",
            ": t1 : [[a]][[a_]]x[[/a]]\n+* H[[/a]]\nplain",
            "<dl>\n<dt>t1</dt>\n<dd><a href=\"\"></a><a href=\"\">x</a></dd>\n</dl>\n<h1><span>H</span></h1><p>plain</p>",
        ),
        (
            "rc328-16",
            "[[a]]p1\n\n> [[a_ href=\"#y\"]]lk_[[/a]]\n>> ^^sup^^[[/a]]",
            "<p><a href=\"\">p1</a></p><blockquote><a href=\"\"></a><a href=\"\"></a><a href=\"#y\">lk_</a><blockquote><sup>sup</sup></blockquote></blockquote>",
        ),
        (
            "rc328-17",
            "[[a]][[tabview]]\n[[tab A]]\n[[size 120%]]big[[/size]]\n[[/tab]]\n[[tab B]]\n@@//lit//@@\n[[/tab]]\n[[/tabview]]\n\n> [[a_ href=\"#y\"]]lk_[[/a]]\n>> ^^sup^^[[/a]]",
            "<p><a href=\"\">[[tabview]]<br />\n[[tab A]]<br />\n<span style=\"font-size:120%;\">big</span><br />\n[[/tab]]<br />\n[[tab B]]<br />\n<span style=\"white-space: pre-wrap;\">//lit//</span><br />\n[[/tab]]<br />\n[[/tabview]]</a></p><blockquote><a href=\"\"></a><a href=\"\"></a><a href=\"#y\">lk_</a><blockquote><sup>sup</sup></blockquote></blockquote>",
        ),
        (
            "rc328-18",
            "[[a]]p1\n\n> [[a_]]x[[/a]]\n> q2[[/a]]",
            "<p><a href=\"\">p1</a></p><blockquote><a href=\"\"></a><a href=\"\"></a><a href=\"\">x</a><br />\nq2</blockquote>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr330_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "refcorr330-01",
            ": t1 : [[span_]]x[[/span]]\n+* H\n: t2 : y",
            "<dl>\n<dt>t1</dt>\n<dd><span>x</span><h1><span>H</span></h1></dd>\n<dt>t2</dt>\n<dd>y</dd>\n</dl>\n",
        ),
        (
            "refcorr330-02",
            "* item1 [[span_]]x[[/span]]\n+* H\n* item2",
            "<ul>\n<li>item1 <span>x</span><h1><span>H</span></h1></li>\n</ul><ul>\n<li>item2</li>\n</ul>",
        ),
        (
            "refcorr330-03",
            "# item1 [[span_ class=\"c\"]]x[[/span]]\n++* H2\n# item2",
            "<ol>\n<li>item1 <span class=\"c\">x</span><h2><span>H2</span></h2></li>\n</ol><ol>\n<li>item2</li>\n</ol>",
        ),
        (
            "refcorr330-04",
            ": t1 : [[span_]]x[[/span]]\n\n+* H\n: t2 : y",
            "<dl>\n<dt>t1</dt>\n<dd><span>x</span><h1><span>H</span></h1></dd>\n<dt>t2</dt>\n<dd>y</dd>\n</dl>\n",
        ),
        (
            "refcorr330-05",
            "* item1 [[span_]]x[[/span]]\n\n+* H\n* item2",
            "<ul>\n<li>item1 <span>x</span><h1><span>H</span></h1></li>\n</ul><ul>\n<li>item2</li>\n</ul>",
        ),
        (
            "refcorr330-06",
            ": t1 : [[span]]x[[/span]]\n+* H\n* item1 [[span]]y[[/span]]\n++* H2",
            "<dl>\n<dt>t1</dt>\n<dd><span>x</span></dd>\n</dl>\n<h1><span>H</span></h1><ul>\n<li>item1 <span>y</span></li>\n</ul><h2><span>H2</span></h2>",
        ),
        (
            "refcorr330-07",
            "[[a_]][[div class=\"b\"]]\n,,sub,,\n[[/div]]\n\n[[tabview]]\n[[tab A]]\n[[a href=\"#a\"]]lk[[/a]]\n[[/tab]]\n[[tab B]]\n[[raw]]//raw//[[/raw]]\n[[/tab]]\n[[/tabview]]\n\n[[=]]\n--strike--\n[[/=]][[/a]]",
            "<a href=\"\"></a>\n<div class=\"b\"><p><sub>sub</sub></p></div><div id=\"wiki-tabview-cb1b29f812e5161287fa4c26392f9b9a\" class=\"yui-navset\"><ul class=\"yui-nav\"><li class=\"selected\"><a href=\"javascript:;\"><em>A</em></a></li><li><a href=\"javascript:;\"><em>B</em></a></li></ul><div class=\"yui-content\"><div id=\"wiki-tab-0-0\"><p><a href=\"#a\">lk</a></p></div><div id=\"wiki-tab-0-1\" style=\"display:none\"><p>[[raw]]<em>raw</em>[[/raw]]</p></div></div></div><p>[[=]]<br />\n<span style=\"text-decoration: line-through;\">strike</span><br />\n[[/=]]</p>",
        ),
        (
            "refcorr330-08",
            "[[a_]][[tabview]]\n[[tab A]]\n[[a href=\"#a\"]]lk[[/a]]\n[[/tab]]\n[[/tabview]]\n\ntrail[[/a]]",
            "<p><a href=\"\">[[tabview]]<br />\n[[tab A]]<br /></a> <a href=\"#a\">lk</a>[[/tab]]<br />\n[[/tabview]]</p><p>trail</p>",
        ),
        (
            "refcorr330-09",
            "[[a_]][[tabview]]\n[[tab A]]\n[[a href=\"#a\"]]lk[[/a]]\n[[/tab]]\n[[/tabview]]\ntrail[[/a]]",
            "<p><a href=\"\">[[tabview]]<br />\n[[tab A]]<br /></a> <a href=\"#a\">lk</a>[[/tab]]<br />\n[[/tabview]]<br />\ntrail</p>",
        ),
        (
            "refcorr330-10",
            "[[a_]][[table]][[row]][[cell]][[a href=\"#a\"]]lk[[/a]][[/cell]][[/row]][[/table]]\n\ntrail[[/a]]",
            "<p><a href=\"\"></a></p><table>\n<tr>\n<td><a href=\"#a\">lk</a></td>\n</tr>\n</table><p>trail</p>",
        ),
        (
            "refcorr330-11",
            "[[a]][[tabview]]\n[[tab A]]\n[[a href=\"#a\"]]lk[[/a]]\n[[/tab]]\n[[/tabview]]\n\ntrail[[/a]]",
            "<p><a href=\"\">[[tabview]]<br />\n[[tab A]]<br /></a> <a href=\"#a\">lk</a><br />\n[[/tab]]<br />\n[[/tabview]]</p><p>trail</p>",
        ),
        (
            "refcorr330-12",
            "[[a]][[table]]\n[[row]]\n[[cell]]__under__[[/cell]]\n[[hcell]][[span class=\"c\"]]sp[[/span]][[/hcell]]\n[[/row]]\n[[/table]]\n\n[[a]]##blue|col##\n: k : v\n[[/a]]\n[[note]]\n**bold**\n[[/note]][[/a]]",
            "<p><a href=\"\"></a></p><table>\n<tr>\n<td><span style=\"text-decoration: underline;\">under</span></td>\n<th><span class=\"c\">sp</span></th>\n</tr>\n</table><a href=\"\"></a><a href=\"\"><span style=\"color: blue\">col</span><br /></a><dl>\n<dt>k</dt>\n<dd>v</dd>\n</dl>\n<div class=\"wiki-note\"><p><strong>bold</strong></p></div>\n",
        ),
        (
            "refcorr330-13",
            "[[a]][[table]][[row]][[cell]]c[[/cell]][[/row]][[/table]]\n\n[[a]]x\n: k : v\n[[/a]]\npost[[/a]]",
            "<p><a href=\"\"></a></p><table>\n<tr>\n<td>c</td>\n</tr>\n</table><a href=\"\"></a><a href=\"\">x<br /></a><dl>\n<dt>k</dt>\n<dd>v</dd>\n</dl>\n<p><br />\npost</p>",
        ),
        (
            "refcorr330-14",
            "[[a]][[table]][[row]][[cell]]c[[/cell]][[/row]][[/table]]\n[[a]]x\n: k : v\n[[/a]]\n[[note]]\nb\n[[/note]][[/a]]",
            "<p><a href=\"\"></a></p><table>\n<tr>\n<td>c</td>\n</tr>\n</table><a href=\"\"></a><a href=\"\">x<br /></a><dl>\n<dt>k</dt>\n<dd>v</dd>\n</dl>\n<div class=\"wiki-note\"><p>b</p></div>\n",
        ),
        (
            "refcorr330-15",
            "[[a]][[div]]\nd\n[[/div]]\n\n[[a]]x\n: k : v\n[[/a]]\n[[note]]\nb\n[[/note]][[/a]]",
            "<a href=\"\"></a><div><p>d</p></div><a href=\"\">x<br /></a><dl>\n<dt>k</dt>\n<dd>v</dd>\n</dl>\n<div class=\"wiki-note\"><p>b</p></div>\n",
        ),
        (
            "refcorr330-16",
            "[[a]][[table]][[row]][[cell]]c[[/cell]][[/row]][[/table]]\n\n[[a]]x[[/a]]\n[[note]]\nb\n[[/note]][[/a]]",
            "<p><a href=\"\"></a></p><table>\n<tr>\n<td>c</td>\n</tr>\n</table><p><a href=\"\"></a><a href=\"\">x</a></p><div class=\"wiki-note\"><p>b</p></div>\n",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}
