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
        page: Cow::Borrowed("block-parser-parity"),
        category: None,
        site: Cow::Borrowed("scp-wiki"),
        title: Cow::Borrowed("Block parser parity"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    };
    let (tree, _errors) = ftml::parse(&tokens, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn wikidot_refcorr_math_body_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "i206-math-in-footnote-after-lead",
            "|| [[$ x^2 $]] || [[eref e1]] ||\n\nText[[footnote]]Inline [[$ y^2 $]] and block:\n[[math e1]]\nz = 1\n[[/math]]\n[[/footnote]]",
            "<table class=\"wiki-content-table\">\n<tr>\n<td><span class=\"math-inline\">$x^2$</span></td>\n<td><a class=\"eref\" href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('equation-1')\">1</a></td>\n</tr>\n</table><p>Text<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. Inline <span class=\"math-inline\">$y^2$</span> and block:<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} z = 1 \\end{equation}</div></div></div>",
        ),
        (
            "i206-math-in-footnote-blankline-before",
            "Text[[footnote]]Lead:\n\n[[math]]\nz = 1\n[[/math]]\n[[/footnote]]",
            "<p>Text<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. Lead:<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} z = 1 \\end{equation}</div></div></div>",
        ),
        (
            "i235-math-date",
            "[[math]]\nx + [[date 0]]\n[[/math]]",
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\"></div>",
        ),
        (
            "i235-math-code-html-iframe-combined",
            "[[math]]\n[[code]]\nx\n[[/code]]\n[[/math]]\n\n[[math]]\n[[html]]\n<b>x</b>\n[[/html]]\n[[/math]]\n\n[[math]]\nx + [[iframe http://example.com width=\"100\"]]\n[[/math]]",
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\"></div>\n<span class=\"equation-number\">(2)</span>\n<div class=\"math-equation\" id=\"equation-2\"></div>\n<span class=\"equation-number\">(3)</span>\n<div class=\"math-equation\" id=\"equation-3\"></div>",
        ),
        (
            "i235-math-code",
            "[[math]]\n[[code]]\nx\n[[/code]]\n[[/math]]",
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\"></div>",
        ),
        (
            "i235-math-html",
            "[[math]]\n[[html]]\n<b>x</b>\n[[/html]]\n[[/math]]",
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\"></div>",
        ),
        (
            "i235-math-iframe",
            "[[math]]\nx + [[iframe http://example.com width=\"100\"]]\n[[/math]]",
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\"></div>",
        ),
        (
            "i378-w59-s3-min-03-ul_-li-math-li_-code",
            "[[ul_]]\n[[li]]\n[[math lm]]\ny + 2\n[[/math]]\n[[/li]]\n[[li_]]\n[[code]]\nb = 2\n[[/code]]\n[[/li]]\n[[/ul]]\n",
            "<ul>\n<li><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} y + 2 \\end{equation}</div>\n<p>[[li_]]</p>\n<div class=\"code\">\n<pre><code>b = 2</code></pre></div><br />\n[[/li]]</li>\n</ul>",
        ),
        (
            "i379-w59-s3-min-09-pipe-table-before-ul_-math-code",
            "|| c1 || c2 ||\n\n[[ul_]]\n[[li]]\n[[math lm]]\ny + 2\n[[/math]]\n[[/li]]\n[[li_]]\n[[code]]\nb = 2\n[[/code]]\n[[/li]]\n[[/ul]]\n",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>c1</td>\n<td>c2</td>\n</tr>\n</table><p>[[li_]]</p><div class=\"code\">\n<pre><code>b = 2</code></pre></div><br />\n[[/li]]",
        ),
        (
            "i378-var-unscored-ul-li-math-li_-code",
            "[[ul]]\n[[li]]\n[[math lm]]\ny + 2\n[[/math]]\n[[/li]]\n[[li_]]\n[[code]]\nb = 2\n[[/code]]\n[[/li]]\n[[/ul]]\n",
            "<ul>\n<li><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} y + 2 \\end{equation}</div>\n<p>[[li_]]</p>\n<div class=\"code\">\n<pre><code>b = 2</code></pre></div><br />\n[[/li]]</li>\n</ul><br />\n",
        ),
        (
            "i379-var-pipe-table-before-unscored-ul-math-code",
            "|| c1 || c2 ||\n\n[[ul]]\n[[li]]\n[[math lm]]\ny + 2\n[[/math]]\n[[/li]]\n[[li_]]\n[[code]]\nb = 2\n[[/code]]\n[[/li]]\n[[/ul]]\n",
            "<table class=\"wiki-content-table\">\n<tr>\n<td>c1</td>\n<td>c2</td>\n</tr>\n</table><ul>\n<li><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} y + 2 \\end{equation}</div>\n<p>[[li_]]</p>\n<div class=\"code\">\n<pre><code>b = 2</code></pre></div><br />\n[[/li]]</li>\n</ul><br />\n",
        ),
        (
            "i427-live-witness-ul-math-between-li",
            "[[ul]]\n[[li]]A[[/li]]\n[[math]]\na=b\n[[/math]]\n[[li]]B[[/li]]\n[[/ul]]",
            "<ul>\n<li>A<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} a=b \\end{equation}</div></li>\n<li>B</li>\n</ul><br />\n",
        ),
        (
            "i427-var-ol-math-between-li",
            "[[ol]]\n[[li]]A[[/li]]\n[[math]]\na=b\n[[/math]]\n[[li]]B[[/li]]\n[[/ol]]",
            "<ol>\n<li>A<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} a=b \\end{equation}</div></li>\n<li>B</li>\n</ol><br />\n",
        ),
        (
            "i425-min-03-scored-span-blank-line-math",
            "[[code]]\nx\n[[/code]]\n\n[[span_ class=\"rs\"]]s [[/span]]\n\n[[math]]\ny = 1\n[[/math]]",
            "<div class=\"code\">\n<pre><code>x</code></pre></div><span class=\"rs\">s</span><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} y = 1 \\end{equation}</div>",
        ),
        (
            "i451-witness",
            "[[math]]\na\n[[/math]]\nAfter\n[[span_]]b[[/span]]\n[[math]]\nc\n[[/math]]",
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} a \\end{equation}</div>After<span>b</span><span class=\"equation-number\">(2)</span>\n<div class=\"math-equation\" id=\"equation-2\">\\begin{equation} c \\end{equation}</div>",
        ),
        (
            "i451-var-single-math",
            "After\n[[span_]]b[[/span]]\n[[math]]\nc\n[[/math]]",
            "After<span>b</span><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} c \\end{equation}</div>",
        ),
        (
            "i451-var-math-align",
            "After\n[[span_]]b[[/span]]\n[[math type=\"align\"]]\nx = y\n[[/math]]",
            "After<span>b</span><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{align} x = y \\end{align}</div>",
        ),
        (
            "i451-var-math-blank-line",
            "After\n[[span_]]b[[/span]]\n\n[[math]]\nc\n[[/math]]",
            "After<span>b</span><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} c \\end{equation}</div>",
        ),
        (
            "i451-var-trailing-prose",
            "After\n[[span_]]b[[/span]]\n[[math]]\nc\n[[/math]]\n[[span_]]d[[/span]]\nTail",
            "After<span>b</span><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} c \\end{equation}</div><span>d</span>Tail",
        ),
        (
            "i451-var-empty-scored-span-math",
            "[[span_]][[/span]]\n[[math]]\nc\n[[/math]]",
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} c \\end{equation}</div>",
        ),
        (
            "575-witness-code-math",
            "[[div class=\"sw3\"]]\n[[a_ href=\"#s3\"]]\n[[image https://example.com/c.png]]\n@@raw@@\n[[/a]]\n[[code]]\nx = 1\n[[/code]]\n[[/div]]\n[[div class=\"sw4\"]]\n[[a_ href=\"#s4\"]]\n[[image https://example.com/d.png]]\n@@raw2@@\n[[/a]]\n[[math]]\ny = 2\n[[/math]]\n[[/div]]",
            "<div class=\"sw3\"><span style=\"white-space: pre-wrap;\">raw</span><div class=\"code\">\n<pre><code>x = 1</code></pre></div></div>\n\n<div class=\"sw4\"><span style=\"white-space: pre-wrap;\">raw2</span><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} y = 2 \\end{equation}</div></div>",
        ),
        (
            "595-var-math",
            "[[div]]\nBefore\n[[a_ href=\"#x\"]]\nLink\n[[/a]]\n[[math]]\ny = 2\n[[/math]]\n[[/div]]",
            "<div>Before<a href=\"#x\">Link</a><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} y = 2 \\end{equation}</div></div>",
        ),
        (
            "606-witness-code-math",
            "[[a_ href=\"#outer\"]]\nOuter\n[[a href=\"#mid\"]]\nMid\n[[/a]]\n[[code]]\nx = 1\n[[/code]]\n[[/a]]\nAfter code\n\n[[a_ href=\"#outer2\"]]\nOuter2\n[[a href=\"#mid2\"]]\nMid2\n[[/a]]\n[[math]]\nx + 1\n[[/math]]\n[[/a]]\nAfter math",
            "<a href=\"#outer\">Outer<br /></a> <a href=\"#mid\"><br />\nMid</a><div class=\"code\">\n<pre><code>x = 1</code></pre></div><br />\n<br />\nAfter code<a href=\"#outer2\">Outer2<br /></a> <a href=\"#mid2\"><br />\nMid2</a><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x + 1 \\end{equation}</div><p><br />\nAfter math</p>",
        ),
        (
            "rc236_05_613_unscored_scored_math",
            "[[a href=\"#1\"]]\nOuter\n[[a_ href=\"#2\"]]\nInner\n[[/a]]\n[[math]]\nx + 1\n[[/math]]\n[[/a]]\nAfter math",
            "<p><a href=\"#1\"><br />\nOuter</a><a href=\"#2\">Inner<br /></a></p><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x + 1 \\end{equation}</div>After math",
        ),
        (
            "rc236_09_614_unscored_unscored_math_tail",
            "[[a href=\"#1\"]]\nOuter\n[[a href=\"#2\"]]\nInner\n[[/a]]\n[[math]]\nx + 1\n[[/math]]\n[[/a]]\nAfter math",
            "<p><a href=\"#1\"><br />\nOuter<br /></a> <a href=\"#2\"><br />\nInner<br /></a></p><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x + 1 \\end{equation}</div><p><br />\nAfter math</p>",
        ),
        (
            "rc236_10_614_unscored_unscored_math_blank",
            "[[a href=\"#1\"]]\nOuter\n[[a href=\"#2\"]]\nInner\n[[/a]]\n[[math]]\nx + 1\n[[/math]]\n[[/a]]\n\nAfter blank",
            "<p><a href=\"#1\"><br />\nOuter<br /></a> <a href=\"#2\"><br />\nInner<br /></a></p><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x + 1 \\end{equation}</div><p>After blank</p>",
        ),
        (
            "rc236_14_619_scored_h1_unscored_math",
            "[[a_ href=\"#outer\"]]\n+ H\n[[a href=\"#inner\"]]\nIn\n[[/a]]\n[[math]]\nx = 1\n[[/math]]\n[[/a]]\nAfter",
            "<h1 id=\"toc0\"><a href=\"#outer\"><span>H</span></a></h1><a href=\"#outer\"></a><a href=\"#inner\"><br />\nIn</a><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x = 1 \\end{equation}</div><p><br />\nAfter</p>",
        ),
        (
            "refcorr338-01",
            "[[math]]\n[[module Rate ``raw``]]\n[[/math]]",
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\"></div>",
        ),
        (
            "refcorr343-09",
            "[[math]]\n[[math]]\nx\n[[/MATH]]\n[[/math]]",
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} [[math]] x \\end{equation}</div><p>[[/math]]</p>",
        ),
        (
            "refcorr354-bd16",
            "[[math eq]]\n@@aa @<x>@ bb@@\n[[/math]]\n[[eref eq]]\n\n[reader@example.org [[$q$]]]",
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\"></div><p><a class=\"eref\" href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('equation-1')\">1</a></p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�9�</span></p>",
        ),
        (
            "refcorr360-cu17",
            "Text[[footnote]]n\n\n[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n[[math]]\nx\n[[/math]][[/footnote]]\n\n[reader@example.org [[$Fq$]]]",
            "<p>Text<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�41�</span></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. n\n<ul>\n<li>a\n<p>b</p>\n</li>\n</ul>\n[[math]]<br />\nx<br />\n[[/math]]</div></div>",
        ),
        (
            "refcorr363-dm01",
            "[[table]]\n[[row]]\n[[cell]]\n[[=]]\n[[ul]]\n[[li]]\n[[=]]\n[[tabview]]\n[[tab A]]\n[[=]]\n[[blockquote]]\n[[table]]\n[[row]]\n[[cell]]\n[[math]]\nm\n[[/math]]\n[[/cell]]\n[[/row]]\n[[/table]]\n[[/blockquote]]\n[[/=]]\n[[/tab]]\n[[/tabview]]\n[[/=]]\n[[/li]]\n[[/ul]]\n[[/=]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td><div style=\"text-align: center;\"><ul>\n<li><div style=\"text-align: center;\"><div id=\"wiki-tabview-cb1b29f812e5161287fa4c26392f9b9a\" class=\"yui-navset\"><ul class=\"yui-nav\"><li class=\"selected\"><a href=\"javascript:;\"><em>A</em></a></li></ul><div class=\"yui-content\"><div id=\"wiki-tab-0-0\"><div style=\"text-align: center;\"><p>[[blockquote]]</p><table>\n<tr>\n<td><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} m \\end{equation}</div></td>\n</tr>\n</table><p>[[/blockquote]]</p></div></div></div></div></div><br /></li>\n</ul></div></td>\n</tr>\n</table>",
        ),
        (
            "refcorr367-dm01",
            "[[table]]\n[[row]]\n[[cell]]\n[[=]]\n[[ul]]\n[[li]]\n[[=]]\n[[tabview]]\n[[tab A]]\n[[=]]\n[[blockquote]]\n[[table]]\n[[row]]\n[[cell]]\n[[math]]\nm\n[[/math]]\n[[/cell]]\n[[/row]]\n[[/table]]\n[[/blockquote]]\n[[/=]]\n[[/tab]]\n[[/tabview]]\n[[/=]]\n[[/li]]\n[[/ul]]\n[[/=]]\n[[/cell]]\n[[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td><div style=\"text-align: center;\"><ul>\n<li><div style=\"text-align: center;\"><div id=\"wiki-tabview-cb1b29f812e5161287fa4c26392f9b9a\" class=\"yui-navset\"><ul class=\"yui-nav\"><li class=\"selected\"><a href=\"javascript:;\"><em>A</em></a></li></ul><div class=\"yui-content\"><div id=\"wiki-tab-0-0\"><div style=\"text-align: center;\"><p>[[blockquote]]</p><table>\n<tr>\n<td><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} m \\end{equation}</div></td>\n</tr>\n</table><p>[[/blockquote]]</p></div></div></div></div></div><br /></li>\n</ul></div></td>\n</tr>\n</table>",
        ),
        (
            "refcorr368-cj02",
            "[[div_ class=\"u1\"]]\n  [!-- uc --]\n[[a_ href=\"http://example.com/u1\"]]\nupper1 [[a href=\"http://example.com/u2\"]]in[[/a]] tail\n[[/a]]\n[[note]]\nmixed note\n[[/note]]\n[[code]]\nmixed code\n[[/code]]\n[[math]]\nx+1\n[[/math]]\n[[/div]]\n\n[reader@example.org [[$cm$]]]",
            "<div class=\"u1\">mixed note<br />\n[[/note]]\n<div class=\"code\">\n<pre><code>mixed code</code></pre></div>\n<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x+1 \\end{equation}</div></div><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�91�</span></p>",
        ),
        (
            "refcorr368-ee09",
            "[[a_ href=\"#outer\"]]\n+ H\n[[a href=\"#inner\"]]\nIn\n[[/a]]\n[[math]]\nx = 1\n[[/math]]\n[[/a]]\nAfter\n\n[reader@example.org [[$at$]]]",
            "<h1 id=\"toc0\"><a href=\"#outer\"><span>H</span></a></h1><a href=\"#outer\"></a><a href=\"#inner\"><br />\nIn</a><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x = 1 \\end{equation}</div><p><br />\nAfter</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�41�</span></p>",
        ),
        (
            "refcorr368-eh08",
            "[[a_ href=\"#outer\"]]\nOuter\n[[a href=\"#mid\"]]\nMid\n[[/a]]\n[[code]]\nx = 1\n[[/code]]\n[[/a]]\nAfter code\n\n[[a_ href=\"#outer2\"]]\nOuter2\n[[a href=\"#mid2\"]]\nMid2\n[[/a]]\n[[math]]\nx + 1\n[[/math]]\n[[/a]]\nAfter math\n\n[reader@example.org [[$an$]]]",
            "<a href=\"#outer\">Outer<br /></a> <a href=\"#mid\"><br />\nMid</a><div class=\"code\">\n<pre><code>x = 1</code></pre></div><br />\n<br />\nAfter code<a href=\"#outer2\">Outer2<br /></a> <a href=\"#mid2\"><br />\nMid2</a><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} x + 1 \\end{equation}</div><p><br />\nAfter math</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�52�</span></p>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}

#[test]
fn wikidot_refcorr_iftags_body_parity() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "refcorr344-05",
            "+ Head [[b]][[/b]]\n\n[[math]]\n[[iftags +nonexistent]]\n[[code]]\nx\n[[/code]]\n[[/iftags]]\na + b\n[[/math]]",
            "<h1 id=\"toc0\"><span>Head [[b]][[/b]]</span></h1><span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} a + b \\end{equation}</div>",
        ),
        (
            "refcorr353-bl10",
            "[[iftags +none]]\n[[module M_Hold arg=\"@@x@@\"]]\n@@other@@\n[[/module]]\n[[/iftags]]\n\n[reader@example.org [[$h$]]]",
            "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�3�</span></p>",
        ),
        (
            "refcorr353-bm22",
            "[[iftags +absent]]\n[[module F_Probe]]\n[[form]]\nx: y\n[[/form]]\n[[/module]]\n[[/iftags]]\n\n[reader@example.org [[$f$]]]",
            "<p><span class=\"wiki-email\">gro.elpmaxe|redaer#�3�</span></p>",
        ),
        (
            "refcorr354-bd14",
            "[[iftags +missing]]@@left @<z>@ right@@[[/iftags]]\nkept\n\n[reader@example.org [[$q$]]]",
            "<p>kept</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�5�</span></p>",
        ),
        (
            "refcorr357-cj28",
            "[[iftags -missing]]\nA\n  [!--x--]\nB\n[[/iftags]]\n\n[reader@example.org [[$cm$]]]",
            "<p>A<br />\n<br />\nB</p><p><span class=\"wiki-email\">gro.elpmaxe|redaer#�7�</span></p>",
        ),
    ];
    for (id, source, expected) in cases {
        assert_eq!(render_wikidot(source), *expected, "case {id}");
    }
}
