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
        page: Cow::Borrowed("explicit-list-parity"),
        category: None,
        site: Cow::Borrowed("scp-wiki"),
        title: Cow::Borrowed("Explicit list parity"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    };
    let (tree, _errors) = ftml::parse(&tokens, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn issue_2718_definition_lists_inside_and_adjacent_to_explicit_lists() {
    assert_eq!(
        render_wikidot("[[ul]]\n: term : def\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none\">: term : def</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a[[/li]]\n: term : def\n[[li]]b[[/li]]\n[[/ul]]"),
        "<ul>\n<li>a: term : def</li>\n<li>b</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a[[/li]]\n[[/ul]]\n: term : def"),
        "<ul>\n<li>a</li>\n</ul>\n: term : def",
    );
    assert_eq!(
        render_wikidot(": term : [[ul]]\n: t2 : [[li]]a[[/li]]\n[[/ul]]"),
        "<dl>\n<dt>term</dt>\n<dd><ul>\n<li style=\"list-style: none\">: t2 :</li>\n<li>a</li>\n</ul></dd>\n</dl>\n",
    );
}

#[test]
fn issue_2719_explicit_lists_in_native_lists_and_paragraph_wrapping() {
    assert_eq!(
        render_wikidot("* [[ul]][[li]]a[[/li]][[/ul]]"),
        "<ul>\n<li>\n<ul>\n<li>a</li>\n</ul>\n</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot("[[ul]][[li]]a\n* b\nc[[/li]][[/ul]]"),
        "<ul>\n<li>a\n<ul>\n<li>b</li>\n</ul>\n\n<p>c</p>\n</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a\n----\nb[[/li]]\n[[/ul]]"),
        "<ul>\n<li>a<hr>\n<p>b</p>\n</li>\n</ul><br />\n",
    );
    // The plain root leads below dissolve, per the refcorr352-v01/v05
    // live captures (plain lead before [[ul]] at page root, EOF); the
    // wrapped expectations here predated those captures.
    assert_eq!(
        render_wikidot("lead[[ul]][[li]]a[[/li]][[/ul]]"),
        "lead<ul>\n<li>a</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("lead\n[[ul]][[li]]a[[/li]][[/ul]]"),
        "lead<br />\n<ul>\n<li>a</li>\n</ul><br />\n",
    );
}

#[test]
fn issue_2717_uppercase_unclosed_and_nested_same_kind_explicit_lists() {
    assert_eq!(
        render_wikidot("[[UL]][[li]]a[[/li]]"),
        "<p>[[UL]][[li]]a[[/li]]</p>",
    );
    assert_eq!(render_wikidot("[[UL]][[li]]a"), "<p>[[UL]][[li]]a</p>",);
    assert_eq!(render_wikidot("[[UL]]A[[ul]]B[[/ul]]"), "A[[ul]]B<br />\n",);
    assert_eq!(
        render_wikidot("[[ul]]A[[UL]]B[[/ul]]"),
        "<ul>\n<li style=\"list-style: none\">A[[UL]]B</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]][[ul]][[li]]a[[/li]][[/ul]]"),
        "<ul>\n<li style=\"list-style: none\">[[ul]]</li>\n<li>a</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]][[li]]a[[/li]]][[/ul]]"),
        "<ul>\n<li>a]</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]][[li]]a[[UL]][[li]]b[[/li]][[/UL]][[/li]][[/ul]]"),
        "<ul>\n<li>a</li>\n<li>b</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]][[ol]]A[[/ul]][[/ol]]"),
        "<ul>\n<li style=\"list-style: none; display: inline\">\n<ol>\n<li style=\"list-style: none\">A</li>\n</ol>\n</li>\n</ul><br />\n",
    );
}

#[test]
fn issue_2720_crossed_div_and_unclosed_uppercase_in_collapsible() {
    assert_eq!(
        render_wikidot("[[ul]][[div]][[li]]a[[/li]][[/ul]][[/div]]"),
        "<ul>\n<li style=\"list-style: none\">[[div]]</li>\n<li>a</li>\n</ul>\n[[/div]]",
    );
    let html = render_wikidot("[[collapsible]][[UL]][[li]]a[[/li]][[/collapsible]]");
    assert!(
        html.contains(
            "<div class=\"collapsible-block-content\"><p>[[UL]][[li]]a[[/li]]</p></div>"
        ),
        "unexpected collapsible HTML: {html}",
    );
}

#[test]
fn issue_2720_2_crossed_collapsible_ul_trailing_break() {
    let html_2 =
        render_wikidot("[[collapsible]][[ul]][[li]]a[[/collapsible]][[/li]][[/ul]]");
    assert!(
        html_2.ends_with("</div><br />\n") || html_2.ends_with("</div>\n<br />\n"),
        "2720-2 unexpected HTML: {html_2:?}",
    );
}

#[test]
fn issue_2720_3_crossed_ul_collapsible_literal_li() {
    let html_3 =
        render_wikidot("[[ul]][[collapsible]][[li]]a[[/ul]][[/li]][[/collapsible]]");
    assert!(
        html_3.contains("<div class=\"collapsible-block-content\"><p>[[li]]a</p></div>")
            && html_3.contains("[[/li]]"),
        "2720-3 unexpected HTML: {html_3:?}",
    );
}

#[test]
fn issue_2720_5_blockquote_li_inside_ul() {
    assert_eq!(
        render_wikidot("[[ul]]\n> [[li]]a[[/li]]\n[[/ul]]"),
        "<ul>\n<li style=\"list-style: none; display: inline\"><blockquote><ul>\n<li>a</li>\n</ul></blockquote></li>\n</ul><br />\n",
    );
}

#[test]
fn issue_2720_6_crossed_blockquote_ul_trailing_break() {
    assert_eq!(
        render_wikidot("> [[ul]][[li]]a\n> [[/li]][[li]]b\n[[/li]][[/ul]]"),
        "<blockquote><ul>\n<li>a<br /></li>\n<li>b</li>\n</ul></blockquote><br />\n",
    );
}

#[test]
fn wikidot_refcorr352_deflist_scored_list_and_blank_item_parity() {
    assert_eq!(
        render_wikidot(
            "[[ul_]]\nx\n> q\n: a : b\n[[/ul]]\n\n[[ul_]]\nx\n> q\n: a : b\n[[li]]end[[/li]]\n[[/ul]]",
        ),
        "<ul>\n<li style=\"list-style: none\">x<blockquote><p>q</p></blockquote><dl>\n<dt>a</dt>\n<dd>b</dd>\n</dl>\n</li>\n</ul><ul>\n<li style=\"list-style: none\">x<blockquote><p>q</p></blockquote>: a : b</li>\n<li>end</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot("[[ul_]]\nx\n> q\n: term : desc\n[[/ul]]\n\nafter"),
        "<ul>\n<li style=\"list-style: none\">x<blockquote><p>q</p></blockquote><dl>\n<dt>term</dt>\n<dd>desc</dd>\n</dl>\n</li>\n</ul>\nafter",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]\nA\n\nB\n[[/li]]\n[[/ul]]"),
        "<ul>\n<li>AB<br /></li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]\nfirst\n\nsecond line\n[[/li]]\n[[/ul]]",),
        "<ul>\n<li>firstsecond line<br /></li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]\ntext1\n\ntext2\n[[/li]]\n[[li]]\nplain\n[[/li]]\n[[/ul]]",
        ),
        "<ul>\n<li>text1text2<br /></li>\n<li>plain<br /></li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]\ntext1\n\ntext2\n[[/li]]\n[[li]]\ntext3\n\ntext4\n[[/li]]\n[[/ul]]",
        ),
        "<ul>\n<li>text1\n<p>text2<br /></p>\n</li>\n<li>text3text4<br /></li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]\ntext1\n\ntext2\n\n[[/li]]\n[[/ul]]"),
        "<ul>\n<li>text1\n<p>text2</p>\n</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot("[[span]]A1\n[[ul]]\nX\n[[/span]]\n[[/ul]]\n"),
        "<span>A1<br /></span><ul>\n<li style=\"list-style: none\"><span>X<br /></span></li>\n</ul><br />\n",
    );
}

#[test]
fn wikidot_refcorr352_deflist_trailing_line_in_item_parity() {
    assert_eq!(
        render_wikidot("[[ol]]\n[[li]]x\n> q\n: K : V\nstill[[/li]]\n[[/ol]]"),
        "<ol>\n<li>x<blockquote><p>q</p></blockquote><dl>\n<dt>K</dt>\n<dd>V</dd>\n</dl>\nstill</li>\n</ol><br />\n",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]hi\n> quoted\n: name : meaning\ncontinued\n[[/li]]\n[[/ul]]",
        ),
        "<ul>\n<li>hi<blockquote><p>quoted</p></blockquote><dl>\n<dt>name</dt>\n<dd>meaning</dd>\n</dl>\ncontinued<br /></li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]] line\n> quotation\n: key : value\nextra\n[[/li]]\n[[/ul]]",
        ),
        "<ul>\n<li>line<blockquote><p>quotation</p></blockquote><dl>\n<dt>key</dt>\n<dd>value</dd>\n</dl>\nextra<br /></li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]] one\n> quoted\n: term : def\ncontinued\n[[/li]]\n[[/ul]]\n",
        ),
        "<ul>\n<li>one<blockquote><p>quoted</p></blockquote><dl>\n<dt>term</dt>\n<dd>def</dd>\n</dl>\ncontinued<br /></li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]hi\n> quoted\n: name : meaning\ncontinued\n\n[[/li]]\n[[/ul]]",
        ),
        "<ul>\n<li>hi<blockquote><p>quoted</p></blockquote><dl>\n<dt>name</dt>\n<dd>meaning</dd>\n</dl>\n\n<p>continued</p>\n</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]] left\n> quote\n: key : value\nextra[[/li]]\n[[/ul]]",
        ),
        "<ul>\n<li>left<blockquote><p>quote</p></blockquote><dl>\n<dt>key</dt>\n<dd>value</dd>\n</dl>\nextra</li>\n</ul><br />\n",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]\n: dt1 : dd1\n[[/li]]\n[[li_]]\n: dt2 : dd2\n[[/li]]\n[[/ul]]\n[[ol]]\n[[li]]\nlead\n+ H\n[[/li]]\n[[/ol]]",
        ),
        "<ul>\n<li>: dt1 : dd1<br />\n[[li_]]<br />\n<dl>\n<dt>dt2</dt>\n<dd>dd2</dd>\n</dl>\n\n<p>[[/li]]</p>\n</li>\n</ul><ol>\n<li>lead<h1 id=\"toc0\"><span>H</span></h1></li>\n</ol><br />\n",
    );
}

#[test]
fn wikidot_refcorr360_361_footnote_and_unscored_list_followers_parity() {
    assert_eq!(
        render_wikidot("[[ol_]]\n[[li]]a\n\nb[[/li]]\n[[/ol]]\n> edge"),
        "<ol>\n<li>ab</li>\n</ol><blockquote><p>edge</p></blockquote>",
    );
    assert_eq!(
        render_wikidot("[[ol]]\n[[li]]a\n\nb[[/li]]\n[[/ol]]\n[[div]]\nD\n[[/div]]"),
        "<ol>\n<li>ab</li>\n</ol><br />\n<div><p>D</p></div>",
    );
    assert_eq!(
        render_wikidot("[[ul]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\n+ An H"),
        "<ul>\n<li>ab</li>\n</ul><br />\n<h1 id=\"toc0\"><span>An H</span></h1>",
    );
    assert_eq!(
        render_wikidot(
            "n[[footnote]]note\n\n[[ol]]\n[[li]]a\n\nb[[/li]]\n[[/ol]]\n\n[[/footnote]]",
        ),
        "<p>n<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. note\n<ol>\n<li>ab</li>\n</ol><br />\n</div></div>",
    );
    assert_eq!(
        render_wikidot(
            "Intro[[footnote]][[ul]]\n[[li]]b\n\nc[[/li]]\n[[/ul]][[/footnote]]",
        ),
        "<p>Intro<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup></p><div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div><div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>.\n<ul>\n<li>bc</li>\n</ul><br />\n</div></div>",
    );
}

#[test]
fn wikidot_refcorr363_364_span_pre_list_and_scored_container_parity() {
    assert_eq!(
        render_wikidot(
            "[[span]]left\n[[ul_]]\n[[li]]a\n> : t : v[[/li]]\n[[/ul]]\n[[/span]]",
        ),
        "<p><span>left</span></p><ul>\n<li><span>a<br />\n<br /></span><blockquote><dl>\n<dt><span>t</span></dt>\n<dd><span>v</span></dd>\n</dl>\n</blockquote></li>\n</ul>",
    );
    assert_eq!(
        render_wikidot(
            "[[collapsible]]\ngamma212\n[[ol_]]\n\n[[li]]\na\n\nb[[/li]]\n[[/ol]]\n[[/collapsible]]",
        ),
        "<div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">+&nbsp;show&nbsp;block</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">–&nbsp;hide&nbsp;block</a></div><div class=\"collapsible-block-content\"><p>gamma212</p><ol>\n<li>ab</li>\n</ol></div></div></div>",
    );
    assert_eq!(
        render_wikidot(
            "[[note]]\ngamma212\n[[ol_]]\n\n[[li]]\na\n\nb[[/li]]\n[[/ol]]\n[[/note]]",
        ),
        "<div class=\"wiki-note\"><p>gamma212</p><ol>\n<li>ab</li>\n</ol></div>",
    );
    assert_eq!(
        render_wikidot(
            "[[div]]\none\n[[ol_]]\n\n[[li]]\na\n\nb[[/li]]\n[[/ol]]\n\nafter\n[[/div]]",
        ),
        "<div><p>one</p><ol>\n<li>a\n<p>b</p>\n</li>\n</ol>\nafter</div>",
    );
    assert_eq!(
        render_wikidot("[[ul_]]\n[[li]]a\n\nb[[/li]]\n[[/ul]]\ntail"),
        "<ul>\n<li>a\n<p>b</p>\n</li>\n</ul>\ntail",
    );
}

#[test]
fn wikidot_crossed_alignment_and_alignment_container_list_paragraph_parity() {
    assert_eq!(
        render_wikidot(
            "[[note]]\n\n[[<]]\n[[ol_]]\n\n[[li]]\na\n\nb[[/li]]\n[[/ol]][[/<]][[/note]]",
        ),
        "<div class=\"wiki-note\"><p>[[&lt;]]</p><ol>\n<li>a\n<p>b</p>\n</li>\n</ol>\n[[/&lt;]]</div>",
    );
    assert_eq!(
        render_wikidot(
            "[[=]]\n[[ol]][[li]]a\n\n[[=]]inner[[/=]]\n\nb[[/li]][[/ol]]\n[[/=]]\n\npara",
        ),
        "<div style=\"text-align: center;\"><ol>\n<li>a\n<p>[[=]]inner</p>\n</li>\n</ol></div><p>b [[/=]]</p><p>para</p>",
    );
}

#[test]
fn refcorr359_deflist_item_breaks_table_close_and_lead() {
    // A deflist line inside an explicit list item reaches across the
    // item's list close on live Wikidot (the Deflist rule lands its
    // closing tokens at the next surviving line feed and appends a
    // blank line there), so the enclosing table close sequence no
    // longer matches and the table markup stays literal. The lead
    // before the list stays bare (the run holds a deflist), and the
    // tail lines split at the deflist landing: lines from the landing
    // line on gather as a fresh paragraph.
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[row]][[cell]]\n[[ul]]\n[[li]]k\n: a : b[[/li]]\n[[/ul]][[/cell]][[/row]]\n[[/table]]",
        ),
        "[[table]]<br />\n[[row]][[cell]]<br />\n<ul>\n<li>k<br />\n<dl>\n<dt>a</dt>\n<dd>b</dd>\n</dl>\n</li>\n</ul>\n[[/cell]][[/row]]<p>[[/table]]</p>",
    );
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[row]][[cell]]\n[[ul_]]\n[[li]]k\n: a : b[[/li]]\n[[/ul]][[/cell]][[/row]]\n[[/table]]",
        ),
        "[[table]]<br />\n[[row]][[cell]]<ul>\n<li>k<br />\n<dl>\n<dt>a</dt>\n<dd>b</dd>\n</dl>\n</li>\n</ul>\n[[/cell]][[/row]]<p>[[/table]]</p>",
    );
    // An item whose first element is a blockquote holding the deflist
    // also dissolves the lead.
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[row]][[cell]]\n[[ul_]]\n[[li]]\n> q\n> : key : val[[/li]]\n[[/ul]]\n[[/cell]][[/row]]\n[[/table]]",
        ),
        "[[table]]<br />\n[[row]][[cell]]<ul>\n<li><blockquote>q<br />\n<dl>\n<dt>key</dt>\n<dd>val</dd>\n</dl>\n</blockquote></li>\n</ul>\n[[/cell]][[/row]]<p>[[/table]]</p>",
    );
    // A blockquote deflist that follows item text keeps the lead
    // wrapped.
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[row]][[cell]]\n[[ul_]]\n[[li]]> q\n> : key : val[[/li]]\n[[/ul]]\n[[/cell]][[cell]]tail[[/cell]][[/row]]\n[[/table]]",
        ),
        "<p>[[table]]<br />\n[[row]][[cell]]</p><ul>\n<li>&gt; q<blockquote><dl>\n<dt>key</dt>\n<dd>val</dd>\n</dl>\n</blockquote></li>\n</ul>\n[[/cell]][[cell]]tail[[/cell]][[/row]]<p>[[/table]]</p>",
    );
    // The deflist landing past a following blank line: the closer line
    // after the blank gathers as its own paragraph with no break.
    assert_eq!(
        render_wikidot("[[ol]]\n[[li]]a\n> : test : value[[/li]]\n[[/ol]]\n\n[[/cell]]",),
        "<ol>\n<li>a<blockquote><dl>\n<dt>test</dt>\n<dd>value</dd>\n</dl>\n</blockquote></li>\n</ol><p>[[/cell]]</p>",
    );
    // A content line after the list close absorbs the deflist extent,
    // so the table forms.
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[row]][[cell]]\n[[ul]]\n[[li]]k\n: a : b[[/li]]\n[[/ul]]\nzz\n[[/cell]][[/row]]\n[[/table]]",
        ),
        "<table>\n<tr>\n<td><ul>\n<li>k<br />\n<dl>\n<dt>a</dt>\n<dd>b</dd>\n</dl>\n</li>\n</ul>\nzz</td>\n</tr>\n</table>",
    );
    // A space before the line feed after the list close blocks the
    // unscored list's feed consumption, so the table forms.
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[row]][[cell]]\n[[ul]]\n[[li]]k\n: a : b[[/li]]\n[[/ul]] \n[[/cell]][[/row]]\n[[/table]]",
        ),
        "<table>\n<tr>\n<td>\n<ul>\n<li>k<br />\n<dl>\n<dt>a</dt>\n<dd>b</dd>\n</dl>\n</li>\n</ul>\n</td>\n</tr>\n</table>",
    );
    // Closers on their own lines: the landing falls after the cell
    // close, so the tail split starts one line earlier.
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[row]][[cell]]\n[[ul]]\n[[li]]k\n: a : b[[/li]]\n[[/ul]]\n[[/cell]][[/row]]\n[[/table]]",
        ),
        "[[table]]<br />\n[[row]][[cell]]<br />\n<ul>\n<li>k<br />\n<dl>\n<dt>a</dt>\n<dd>b</dd>\n</dl>\n</li>\n</ul>\n[[/cell]][[/row]]<p>[[/table]]</p>",
    );
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[row]][[cell]]\n[[ul_]]\n[[li]]k\n: a : b[[/li]]\n[[/ul]]\n[[/cell]]\n[[/row]]\n[[/table]]",
        ),
        "[[table]]<br />\n[[row]][[cell]]<ul>\n<li>k<br />\n<dl>\n<dt>a</dt>\n<dd>b</dd>\n</dl>\n</li>\n</ul>\n[[/cell]]<p>[[/row]]<br />\n[[/table]]</p>",
    );
    // A blank line after the cell close is absorbed the same way.
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[row]][[cell]]\n[[ul_]]\n[[li]]k\n: a : b[[/li]]\n[[/ul]]\n[[/cell]]\n\n[[/row]]\n[[/table]]",
        ),
        "[[table]]<br />\n[[row]][[cell]]<ul>\n<li>k<br />\n<dl>\n<dt>a</dt>\n<dd>b</dd>\n</dl>\n</li>\n</ul>\n[[/cell]]<p>[[/row]]<br />\n[[/table]]</p>",
    );
    // Comment lines are transparent to the extent: the comment line
    // leaves no line boundary, for unscored and scored lists alike.
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[row]][[cell]]\n[[ul]]\n[[li]]k\n: a : b[[/li]]\n[[/ul]]\n[!--x--]\n[[/cell]][[/row]]\n[[/table]]",
        ),
        "[[table]]<br />\n[[row]][[cell]]<br />\n<ul>\n<li>k<br />\n<dl>\n<dt>a</dt>\n<dd>b</dd>\n</dl>\n</li>\n</ul>\n[[/cell]][[/row]]<p>[[/table]]</p>",
    );
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[row]][[cell]]\n[[ul_]]\n[[li]]k\n: a : b[[/li]]\n[[/ul]]\n[!--x--]\n[[/cell]][[/row]]\n[[/table]]",
        ),
        "[[table]]<br />\n[[row]][[cell]]<ul>\n<li>k<br />\n<dl>\n<dt>a</dt>\n<dd>b</dd>\n</dl>\n</li>\n</ul>\n[[/cell]][[/row]]<p>[[/table]]</p>",
    );
    // A space after the list close leaves the closers on the list's
    // line; the landing is the feed after them.
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[row]][[cell]]\n[[ul]]\n[[li]]k\n: a : b[[/li]]\n[[/ul]] [[/cell]][[/row]]\n[[/table]]",
        ),
        "[[table]]<br />\n[[row]][[cell]]<br />\n<ul>\n<li>k<br />\n<dl>\n<dt>a</dt>\n<dd>b</dd>\n</dl>\n</li>\n</ul>\n[[/cell]][[/row]]<p>[[/table]]</p>",
    );
    // A blockquote deflist after item text keeps the lead wrapped but
    // still breaks the table close.
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[row]][[cell]]\n[[ul_]]\n[[li]]a\n> : key : val[[/li]]\n[[/ul]]\n[[/cell]][[/row]]\n[[/table]]",
        ),
        "<p>[[table]]<br />\n[[row]][[cell]]</p><ul>\n<li>a<blockquote><dl>\n<dt>key</dt>\n<dd>val</dd>\n</dl>\n</blockquote></li>\n</ul>\n[[/cell]][[/row]]<p>[[/table]]</p>",
    );
    // A deflist line that is the item's first content line never forms
    // a deflist, so the table forms and the line stays literal.
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[row]][[cell]]\n[[ol]]\n[[li]]\n: a : b[[/li]]\n[[/ol]]\n[[/cell]][[/row]]\n[[/table]]",
        ),
        "<table>\n<tr>\n<td>\n<ol>\n<li>: a : b</li>\n</ol>\n</td>\n</tr>\n</table>",
    );
    // An item close on its own line keeps the deflist inside the item,
    // so the table forms.
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[row]][[cell]]\n[[ul]]\n[[li]]k\n: a : b\n[[/li]]\n[[/ul]]\n[[/cell]][[/row]]\n[[/table]]",
        ),
        "<table>\n<tr>\n<td>\n<ul>\n<li>k<br />\n<dl>\n<dt>a</dt>\n<dd>b</dd>\n</dl>\n</li>\n</ul>\n</td>\n</tr>\n</table>",
    );
}

#[test]
fn refcorr359_deflist_item_breaks_first_row_close() {
    // When the deflist landing falls between the first row's cell close
    // and its row close, that row close pair no longer matches on live
    // Wikidot: the two rows merge into one row holding both cells, and
    // the damaged row markup is foster-parented before the table.
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[row]][[cell]]\n[[ul_]]\n[[li]]k\n: a : b[[/li]]\n[[/ul]]\n[[/cell]]\n[[/row]]\n[[row]][[cell]]ref[[/cell]]\n[[/row]]\n[[/table]]",
        ),
        "[[/row]]<br />\n[[row]]\n<table>\n<tr>\n<td>\n<ul>\n<li>k<br />\n<dl>\n<dt>a</dt>\n<dd>b</dd>\n</dl>\n</li>\n</ul>\n</td>\n<td>ref</td>\n</tr>\n</table>",
    );
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[row]][[cell]]\n[[ol_]]\n[[li]]k\n: a : b[[/li]]\n[[/ol]]\n[[/cell]]\n[[/row]]\n[[row]][[cell]]end[[/cell]][[/row]]\n[[/table]]",
        ),
        "[[/row]]<br />\n[[row]]\n<table>\n<tr>\n<td>\n<ol>\n<li>k<br />\n<dl>\n<dt>a</dt>\n<dd>b</dd>\n</dl>\n</li>\n</ol>\n</td>\n<td>end</td>\n</tr>\n</table>",
    );
}

#[test]
fn refcorr359_literal_table_lead_wraps_before_scored_list() {
    // A table that never forms (no rows) leaves its opener lines as
    // literal text. Ahead of a scored list, live Wikidot's Paragraph
    // rule wraps a lead whose first line is the table opener, while an
    // ordinary text lead and a deflist-dissolved lead stay bare.
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[ul_]]\n[[li]]a\n> : t : v[[/li]]\n[[/ul]]\n[[/table]]",
        ),
        "<p>[[table]]</p><ul>\n<li>a<blockquote><dl>\n<dt>t</dt>\n<dd>v</dd>\n</dl>\n</blockquote></li>\n</ul>\n[[/table]]",
    );
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[row]]\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n[[/table]]",
        ),
        "<p>[[table]]<br />\n[[row]]</p><ul>\n<li>a</li>\n</ul>\n[[/table]]",
    );
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[table]]\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n[[/table]]",
        ),
        "<p>[[table]]<br />\n[[table]]</p><ul>\n<li>a</li>\n</ul>\n[[/table]]",
    );
    // A lead line holding a non-text inline element still wraps: the
    // element contributes no text to the opener scan, so the first
    // reconstructed line remains the bare table opener.
    assert_eq!(
        render_wikidot("[[table]]\n**x**\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]\n[[/table]]",),
        "<p>[[table]]<br />\n<strong>x</strong></p><ul>\n<li>a</li>\n</ul>\n[[/table]]",
    );
    // Controls: an ordinary lead stays glued, a row-only lead stays
    // glued, and a lead dissolved by a deflist item stays bare.
    assert_eq!(
        render_wikidot("hello\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]"),
        "hello<ul>\n<li>a</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot("[[row]]\n[[ul_]]\n[[li]]a[[/li]]\n[[/ul]]"),
        "[[row]]<ul>\n<li>a</li>\n</ul>",
    );
    assert_eq!(
        render_wikidot(
            "[[table]]\n[[ul_]]\n[[li]]a\n: t : v[[/li]]\n[[/ul]]\n[[/table]]",
        ),
        "[[table]]<ul>\n<li>a<br />\n<dl>\n<dt>t</dt>\n<dd>v</dd>\n</dl>\n</li>\n</ul>\n[[/table]]",
    );
}

#[test]
fn refcorr365_scored_table_tail_swallow_stays_within_the_owning_list() {
    assert_eq!(
        render_wikidot(
            "[[ul_]]\n[[li]]one\n|| A ||\n[[/li]]\n[[/ul]]\n\nMiddle paragraph.\n\n[[ul_]]\n[[li]]two\n|| B ||[[/ul]]\n\nFinal paragraph."
        ),
        "<ul>\n<li>one<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>A</td>\n</tr>\n</table></li>\n</ul>\nMiddle paragraph.<ul>\n<li style=\"list-style: none\">[[li]]two<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>B</td>\n</tr>\n</table>\n",
    );
    assert_eq!(
        render_wikidot("[[ul_]][[li]]x\n|| h ||[[/ul]]\n\n+ Heading"),
        "<ul>\n<li style=\"list-style: none\">[[li]]x<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>h</td>\n</tr>\n</table></li>\n</ul><h1 id=\"toc0\"><span>Heading</span></h1>",
    );
}

#[test]
fn refcorr365_dw18_scored_item_head_keeps_page_tail_after_pipe_table() {
    let html = render_wikidot(
        "[[ul_]]x\n|| x ||\n[[li_]]y[[/li]][[/ul]]\n\n[reader@example.org [[$st$]]]",
    );
    assert!(
        html.contains("<span class=\"wiki-email\">gro.elpmaxe|redaer#"),
        "{html}"
    );
}

#[test]
fn refcorr363_scored_span_item_blank_line_splits_last_paragraph() {
    assert_eq!(
        render_wikidot(
            "[[span_]]\n[[ol_]][[li]]a\n\nb[[/li]][[/ol]]\n[[/span]]\n\n[reader@example.org [[$leadB$]]]",
        ),
        "<ol>\n<li><span>a<br />\n<br /></span>\n<p><span>b</span></p>\n</li>\n</ol><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}11\u{fffd}</span>",
    );
}

#[test]
fn refcorr365_mid_list_table_tail_keeps_enclosing_sibling() {
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]outer1\n[[ul]]\n[[li]]inner\n|| 1 || 2 ||\n[[/li]]\n[[/ul]]\n[[/li]]\n[[li]]outer2[[/li]]\n[[/ul]]\n\n[reader@example.org [[$tlq$]]]",
        ),
        "<ul>\n<li>outer1<br />\n\n<ul>\n<li>inner<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>1</td>\n<td>2</td>\n</tr>\n</table></li>\n</ul>\n</li>\n<li>outer2</li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#�42�</span>",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]outer1\n[[ul]]\n[[li]]inner\n|| z ||\n[[/li]]\n[[/ul]]\n[[/li]]\n[[li]]outer2[[/li]]\n[[/ul]]\n\n[reader@example.org [[$tlq$]]]",
        ),
        "<ul>\n<li>outer1<br />\n\n<ul>\n<li>inner<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>z</td>\n</tr>\n</table></li>\n</ul>\n</li>\n<li>outer2</li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#�22�</span>",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]outer1\n[[ul]]\n[[li]]inner\n|| z ||\n\n[[/li]]\n[[/ul]]\n[[/li]]\n[[li]]outer2[[/li]]\n[[/ul]]\n\n[reader@example.org [[$tlq$]]]",
        ),
        "<ul>\n<li>outer1<br />\n\n<ul>\n<li>inner<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>z</td>\n</tr>\n</table></li>\n</ul>\n</li>\n<li>outer2</li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#�22�</span>",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]outer1\n[[ul_]]\n[[li]]inner\n|| z ||\n[[/li]]\n[[/ul]]\n[[/li]]\n[[li]]outer2[[/li]]\n[[/ul]]\n\n[reader@example.org [[$tlq$]]]",
        ),
        "<ul>\n<li>outer1\n<ul>\n<li>inner<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>z</td>\n</tr>\n</table></li>\n</ul>\n</li>\n<li>outer2</li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}12\u{fffd}</span>",
    );
    assert_eq!(
        render_wikidot(
            "[[ul]]\n[[li]]outer1\n[[ul_]]\n[[li]]inner\n|| z ||\n\n[[/li]]\n[[/ul]]\n[[/li]]\n[[li]]outer2[[/li]]\n[[/ul]]\n\n[reader@example.org [[$tlq$]]]",
        ),
        "<ul>\n<li>outer1\n<ul>\n<li>inner<br />\n<table class=\"wiki-content-table\">\n<tr>\n<td>z</td>\n</tr>\n</table></li>\n</ul>\n</li>\n<li>outer2</li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}12\u{fffd}</span>",
    );
}

#[test]
fn refcorr352_crossed_bold_head_wraps_before_code_or_math_item() {
    assert_eq!(
        render_wikidot(
            "**[[ul]]\n[[li]]\nalpha\n\n[[code]]\nbody\n[[/code]]\n[[/li]]\n[[/ul]]**",
        ),
        "<p>**</p><ul>\n<li>alpha<div class=\"code\">\n<pre><code>body</code></pre></div><br /></li>\n</ul>\n**",
    );
    assert_eq!(
        render_wikidot(
            "**[[ul]]\n[[li]]\nalpha\n\n[[math]]\nbody\n[[/math]]\n[[/li]]\n[[/ul]]**",
        ),
        "<p>**</p><ul>\n<li>alpha<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} body \\end{equation}</div></li>\n</ul>\n**",
    );
}

#[test]
fn refcorr363_size_item_paragraphs_have_no_break_only_span_between() {
    assert_eq!(
        render_wikidot(
            "[[size 115%]]\n[[ol_]]\n[[li]]a\n\nb\n\nc[[/li]]\n[[/ol]]\n[[/size]]\n\n[reader@example.org [[$scopeL$]]]",
        ),
        "<ol>\n<li><span style=\"font-size:115%;\">a<br />\n<br /></span>\n<p><span style=\"font-size:115%;\">b</span></p>\n\n<p><span style=\"font-size:115%;\">c</span></p>\n</li>\n</ol><p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}51\u{fffd}</span></p>",
    );
}

#[test]
fn refcorr363_scored_li_inside_div_or_note_leaves_outer_li_close_intact() {
    for (open, close, wrap_open) in [
        ("[[div]]", "[[/div]]", "<div>"),
        ("[[note]]", "[[/note]]", "<div class=\"wiki-note\">"),
    ] {
        let source = format!(
            "[[ul]]\n[[li]]\n{open}\n[[ol_]]\n[[li_]]k[[/li_]]\n[[/ol_]]\n{close}\n[[/li]]\n[[/ul]]\n[[ul]]\n[[li]]\ny\n[[/li]]\n[[/ul]]\n\n[reader@example.org [[$zc$]]]"
        );
        let html = render_wikidot(&source);
        let expected_prefix = format!(
            "<ul>\n<li>{wrap_open}<ol>\n<li style=\"list-style: none\">[[li_]]k[[/li_]]<br />\n[[/ol_]]</li>\n</ol></div><br /></li>\n<li style=\"list-style: none\">[[ul]]</li>\n<li>y<br /></li>\n</ul><br />\n<span class=\"wiki-email\">gro.elpmaxe|redaer#"
        );
        assert!(html.starts_with(&expected_prefix), "{open}: {html:?}");
    }
}

#[test]
fn refcorr359_deflist_item_tail_gets_own_paragraph() {
    for (name, source, expected) in [
        (
            "bo23",
            "[[table]]\n[[row]][[cell]]\n[[ul_]]\n[[li]]k\n: a : b\nz[[/li]]\n[[/ul]]\n[[/cell]][[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td>\n<ul>\n<li>k<br />\n<dl>\n<dt>a</dt>\n<dd>b</dd>\n</dl>\n\n<p>z</p>\n</li>\n</ul>\n</td>\n</tr>\n</table>",
        ),
        (
            "bo26",
            "[[table]]\n[[row]][[cell]]\n[[ul_]]\n[[li]]k\n: a : b\n\ntext[[/li]]\n[[/ul]]\n[[/cell]][[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td>\n<ul>\n<li>k<br />\n<dl>\n<dt>a</dt>\n<dd>b</dd>\n</dl>\n\n<p>text</p>\n</li>\n</ul>\n</td>\n</tr>\n</table>",
        ),
        (
            "bw05",
            "text\n[[ul_]]\n[[li]]k\n: t : v\n\nq[[/li]]\n[[/ul]]\ntail\n\n[reader@example.org [[$s$]]]",
            "text<ul>\n<li>k<br />\n<dl>\n<dt>t</dt>\n<dd>v</dd>\n</dl>\n\n<p>q</p>\n</li>\n</ul>\ntail\n<p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}81\u{fffd}</span></p>",
        ),
        (
            "bw10",
            "[[cell]]\n[[ul_]]\n[[li]]k\n: t : v\n\nq[[/li]]\n[[/ul]]\n[[/cell]]\n\n[reader@example.org [[$s$]]]",
            "[[cell]]\n<ul>\n<li>k<br />\n<dl>\n<dt>t</dt>\n<dd>v</dd>\n</dl>\n\n<p>q</p>\n</li>\n</ul>\n[[/cell]]<p><span class=\"wiki-email\">gro.elpmaxe|redaer#\u{fffd}21\u{fffd}</span></p>",
        ),
        (
            "nested-in-table-cell",
            "[[table]]\n[[row]][[cell]]\n[[ul]]\n[[li]]\n[[ul_]]\n[[li]]k\n: a : b\nz[[/li]]\n[[/ul]]\n[[/li]]\n[[/ul]]\n[[/cell]][[/row]]\n[[/table]]",
            "<table>\n<tr>\n<td>\n<ul>\n<li>\n<ul>\n<li>k<br />\n<dl>\n<dt>a</dt>\n<dd>b</dd>\n</dl>\n\n<p>z</p>\n</li>\n</ul>\n</li>\n</ul>\n</td>\n</tr>\n</table>",
        ),
        (
            "bare-before-heading",
            "[[ul_]]\n[[li]]k\n: a : b\nz[[/li]]\n[[/ul]]\n+ h",
            "<ul>\n<li>k<br />\n<dl>\n<dt>a</dt>\n<dd>b</dd>\n</dl>\nz</li>\n</ul><h1 id=\"toc0\"><span>h</span></h1>",
        ),
        (
            "bare-before-code",
            "[[ul_]]\n[[li]]k\n: a : b\nz[[/li]]\n[[/ul]]\n[[code]]x[[/code]]",
            "<ul>\n<li>k<br />\n<dl>\n<dt>a</dt>\n<dd>b</dd>\n</dl>\nz</li>\n</ul><div class=\"code\">\n<pre><code>x</code></pre></div>",
        ),
        (
            "bare-before-div-close",
            "[[div]]\n[[ul_]]\n[[li]]k\n: a : b\nz[[/li]]\n[[/ul]]\n[[/div]]\ntail",
            "<div><ul>\n<li>k<br />\n<dl>\n<dt>a</dt>\n<dd>b</dd>\n</dl>\nz</li>\n</ul></div><br />\ntail",
        ),
        (
            "bare-at-eof",
            "[[ul_]]\n[[li]]k\n: a : b\nz[[/li]]\n[[/ul]]",
            "<ul>\n<li>k<br />\n<dl>\n<dt>a</dt>\n<dd>b</dd>\n</dl>\nz</li>\n</ul>",
        ),
    ] {
        assert_eq!(render_wikidot(source), expected, "case {name}");
    }
}
