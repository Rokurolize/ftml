use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

fn render(source: &str) -> String {
    let page_info = PageInfo {
        page: Cow::Borrowed("wikidot-c04-inline-scope"),
        category: None,
        site: Cow::Borrowed("syntax-differential"),
        title: Cow::Borrowed("Wikidot C04 inline scope"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    };
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = source.to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokens = ftml::tokenize(&source);
    let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn c04_blockquote_crossed_bold_color_paragraphs_split_like_live() {
    // ak-045 (Tier 1 live): a crossed bold/color pair on the first quote
    // line must not collapse the following quote paragraphs into <br><br>
    // or literalize their markers.
    assert_eq!(
        render("> **##blue|a:**## x\n> \n> **b:** y\n> \n> ##blue|**c:**##"),
        "<blockquote><p><strong><span style=\"color: blue\">a:</span></strong> x</p><p><strong>b:</strong> y</p><p><span style=\"color: blue\"><strong>c:</strong></span></p></blockquote>",
    );
    // ak-023 (Tier 1 live): crossed bold/monospace on the first line, a
    // second crossed pair on the third line.
    assert_eq!(
        render("> **{{a:** b}}\n> \n> **{{c:** d}}"),
        "<blockquote><p><strong><tt>a:</tt></strong> <tt>b</tt></p><p><strong><tt>c:</tt></strong> <tt>d</tt></p></blockquote>",
    );
    // Same collapse shape with a plain color span on the last line.
    assert_eq!(
        render("> **##blue|a:**## x\n> \n> **b:** y\n> \n> ##blue|c##"),
        "<blockquote><p><strong><span style=\"color: blue\">a:</span></strong> x</p><p><strong>b:</strong> y</p><p><span style=\"color: blue\">c</span></p></blockquote>",
    );
}

#[test]
fn c04_blockquote_guards_keep_live_crossings_and_padded_markers() {
    // A single-space empty quote row (`> `) splits paragraphs on live Wikidot
    // (#2353), so bold markers do not pair across it.
    assert_eq!(
        render("> **a\n> \n> b**"),
        "<blockquote><p>**a</p><p>b**</p></blockquote>",
    );
    // A multi-space empty quote row (`>  `) keeps the crossing bold pair in
    // one paragraph (the C04 split repair must not fire: scopes are unbalanced).
    assert_eq!(
        render("> **a\n>  \n> b**"),
        "<blockquote><p><strong>a<br />\n<br />\nb</strong></p></blockquote>",
    );
    assert_eq!(
        render("> **a\n> b**"),
        "<blockquote><p><strong>a<br />\nb</strong></p></blockquote>",
    );
    // Padded opener without a preceding crossed pair stays literal.
    assert_eq!(
        render("> ** b**\n> \n> c"),
        "<blockquote><p>** b**</p><p>c</p></blockquote>",
    );
    // Plain color spans in separate quote paragraphs are untouched.
    assert_eq!(
        render("> ##blue|a## x\n> \n> ##blue|b##"),
        concat!(
            "<blockquote><p><span style=\"color: blue\">a</span> x</p>",
            "<p><span style=\"color: blue\">b</span></p></blockquote>",
        ),
    );
}

#[test]
fn c04_color_closes_over_url_token_trailing_marker_run() {
    // ak-059 (live-verified): the tokenizer glues `**##` onto the bare URL;
    // the color pair still closes there with the markers as body text.
    assert_eq!(
        render("##red|http://x.com**##"),
        "<p><span style=\"color: red\"><a href=\"http://x.com\">http://x.com</a>**</span></p>",
    );
    assert_eq!(
        render("##red|http://x.com**## tail"),
        "<p><span style=\"color: red\"><a href=\"http://x.com\">http://x.com</a>**</span> tail</p>",
    );
    assert_eq!(
        render("##red|see http://x.com**##"),
        "<p><span style=\"color: red\">see <a href=\"http://x.com\">http://x.com</a>**</span></p>",
    );
    assert_eq!(
        render("##red|http://x.com--##"),
        "<p><span style=\"color: red\"><a href=\"http://x.com\">http://x.com</a>&#8212;</span></p>",
    );
}

#[test]
fn c04_color_url_guards_unchanged() {
    // Ordinary URL close (separate Color token) is untouched.
    assert_eq!(
        render("##red|http://x.com##"),
        "<p><span style=\"color: red\"><a href=\"http://x.com\">http://x.com</a></span></p>",
    );
    assert_eq!(
        render("##red|http://x.com/a#frag##"),
        "<p><span style=\"color: red\"><a href=\"http://x.com/a#frag\">http://x.com/a#frag</a></span></p>",
    );
    // No swallowed closer: the pair stays unformed.
    assert_eq!(
        render("##red|http://x.com**"),
        "<p>##red|<a href=\"http://x.com\">http://x.com</a>**</p>",
    );
    // Empty color body stays literal (pinned by wikidot_color tests).
    assert_eq!(render("##red|##"), "<p>##red|##</p>");
}

#[test]
fn c04_unclosed_underline_pairs_across_bare_cell_like_live() {
    // ak-044 (Tier 1 live): a bare unpaired [[cell]] is literal text on
    // live, so inline pairing runs across it: one color span, underline
    // over the first line only.
    assert_eq!(
        render("##17e610|__/a##\n[[cell]]\n##17e610|__/b##"),
        concat!(
            "<p><span style=\"color: #17e610\">",
            "<span style=\"text-decoration: underline;\">/a</span><br />\n",
            "[[cell]]<br />\n/b</span></p>",
        ),
    );
    // Symmetric inert paths: unpaired hcell head and unpaired cell closer.
    assert_eq!(
        render("##17e610|__/a##\n[[hcell]]\n##17e610|__/b##"),
        concat!(
            "<p><span style=\"color: #17e610\">",
            "<span style=\"text-decoration: underline;\">/a</span><br />\n",
            "[[hcell]]<br />\n/b</span></p>",
        ),
    );
    assert_eq!(
        render("##17e610|__/a##\n[[/cell]]\n##17e610|__/b##"),
        concat!(
            "<p><span style=\"color: #17e610\">",
            "<span style=\"text-decoration: underline;\">/a</span><br />\n",
            "[[/cell]]<br />\n/b</span></p>",
        ),
    );
    // Starred URL token carrying the swallowed closer.
    assert_eq!(
        render("##red|http://x.com*##"),
        "<p><span style=\"color: red\"><a href=\"http://x.com\">http://x.com</a>*</span></p>",
    );
}

#[test]
fn c04_color_url_close_respects_enclosing_block_boundaries() {
    // A color opened inside a real div must not form across the div's
    // closer when the URL carrying the swallowed `##` sits outside it
    // (PHP snapshot-129 rejects, base rejects).
    assert_eq!(
        render("[[div]]\n##red|a\n[[/div]]\nhttp://x.com**##"),
        "<div><p>##red|a</p></div><br />\n<a href=\"http://x.com\">http://x.com</a>**##",
    );
    assert_eq!(
        render("[[note]]\n##red|a\n[[/note]]\nhttp://x.com**##"),
        "<div class=\"wiki-note\"><p>##red|a</p></div><br />\n<a href=\"http://x.com\">http://x.com</a>**##",
    );
    // Fully inside the div, the swallowed close still forms the pair.
    assert_eq!(
        render("[[div]]\n##red|http://x.com**##\n[[/div]]"),
        "<div><p><span style=\"color: red\"><a href=\"http://x.com\">http://x.com</a>**</span></p></div>",
    );
    // An inline span scope is not a barrier body on live: the pair forms
    // across `[[/span]]` exactly as snapshot-129 renders it.
    assert_eq!(
        render("[[span]]\n##red|a\n[[/span]]\nhttp://x.com**##"),
        concat!(
            "<p><span><br />\n<span style=\"color: red\">a<br /></span><br />\n",
            "<a href=\"http://x.com\">http://x.com</a>**</span></p>",
        ),
    );
}

#[test]
fn c04_cell_guards_unchanged() {
    // Real table cells still segment normally.
    assert_eq!(
        render("[[table]]\n[[row]]\n[[cell]]**a**[[/cell]]\n[[/row]]\n[[/table]]"),
        "<table>\n<tr>\n<td><strong>a</strong></td>\n</tr>\n</table>",
    );
    // Single unclosed underline inside one color span stays literal.
    assert_eq!(
        render("##red|__/a##"),
        "<p><span style=\"color: red\">__/a</span></p>",
    );
}

#[test]
fn c04_interactions_with_adjacent_inline_formatting() {
    // Crossed bold/color single-line control (existing pinned shape).
    assert_eq!(
        render("##orange|**ORANGE##-PRIME:**"),
        "<p><span style=\"color: orange\"><strong>ORANGE</strong></span><strong>-PRIME:</strong></p>",
    );
    // Bold immediately around a color span whose body holds a URL plus a
    // bold opener, in a quote with a middle bold paragraph (ak-045 kin).
    assert_eq!(
        render("> **##blue|a:**## x\n> \n> **b:** y\n> \n> __c__ z"),
        concat!(
            "<blockquote><p><strong><span style=\"color: blue\">a:</span></strong> x</p>",
            "<p><strong>b:</strong> y</p>",
            "<p><span style=\"text-decoration: underline;\">c</span> z</p></blockquote>",
        ),
    );
}
