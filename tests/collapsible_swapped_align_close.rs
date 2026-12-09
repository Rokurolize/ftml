use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

fn page_info() -> PageInfo<'static> {
    PageInfo {
        page: Cow::Borrowed("syntax-differential"),
        category: None,
        site: Cow::Borrowed("scp-wiki"),
        title: Cow::Borrowed("Collapsible swapped align close"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    }
}

fn render_wikidot(source: &str) -> String {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = source.to_owned();
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokens = ftml::tokenize(&source);
    let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

const CENTER_BREAK: &str = "<div style=\"text-align: center;\"><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></div><div class=\"collapsible-block-content\"></div><br />\n<div style=\"text-align: left;\"><p>TEXT</p></div></div></div></div>";
const CENTER_NOBREAK: &str = "<div style=\"text-align: center;\"><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></div><div class=\"collapsible-block-content\"></div><div style=\"text-align: left;\"><p>TEXT</p></div></div></div></div>";
const RIGHT_BREAK: &str = "<div style=\"text-align: right;\"><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">S</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">H</a></div><div class=\"collapsible-block-content\"></div><br />\n<div style=\"text-align: left;\"><p>TEXT</p></div></div></div></div>";

const SWAPPED: &str = "[[=]]\n[[collapsible show=\"S\" hide=\"H\"]]\n[[/=]]\n[[<]]\nTEXT\n[[/<]]\n[[/collapsible]]\n";
const SWAPPED_BLANK_SEPARATED: &str = "[[=]]\n[[collapsible show=\"S\" hide=\"H\"]]\n[[/=]]\n\n[[<]]\nTEXT\n[[/<]]\n[[/collapsible]]\n";

#[test]
fn collapsible_swapped_align_closer_keeps_break() {
    let cases: Vec<(&str, String, String)> = vec![
        (
            "fixture-order-control",
            "[[=]]\n[[collapsible show=\"S\" hide=\"H\"]]\n[[/=]]\n[[<]]\nTEXT\n[[/collapsible]]\n[[/<]]\n".to_owned(),
            CENTER_BREAK.to_owned(),
        ),
        (
            "swapped-closers",
            SWAPPED.to_owned(),
            CENTER_BREAK.to_owned(),
        ),
        (
            "right-align-swapped-closers",
            "[[>]]\n[[collapsible show=\"S\" hide=\"H\"]]\n[[/>]]\n[[<]]\nTEXT\n[[/<]]\n[[/collapsible]]\n".to_owned(),
            RIGHT_BREAK.to_owned(),
        ),
        (
            "blank-separated-control",
            "[[=]]\n[[collapsible show=\"S\" hide=\"H\"]]\n[[/=]]\n\n[[<]]\nTEXT\n\n[[/collapsible]]\n[[/<]]\n".to_owned(),
            CENTER_NOBREAK.to_owned(),
        ),
        (
            "div-follower-control",
            "[[=]]\n[[div class=\"card\"]]\ntitle\n[[collapsible show=\"outer\"]]\n[[/=]]\n[[div class=\"tail\"]]\n[[collapsible show=\"inner\"]]\ninner body\n[[/collapsible]]\n[[/div]]\n[[/collapsible]]\n[[/div]]\n".to_owned(),
            "<div style=\"text-align: center;\"><div class=\"card\"><p>title</p><div class=\"collapsible-block\"><div class=\"collapsible-block-folded\"><a class=\"collapsible-block-link\" href=\"javascript:;\">outer</a></div><div class=\"collapsible-block-unfolded\" style=\"display:none\"><div class=\"collapsible-block-unfolded-link\"><a class=\"collapsible-block-link\" href=\"javascript:;\">\u{2013}&nbsp;hide&nbsp;block</a></div><div class=\"collapsible-block-content\"></div><div class=\"tail\"><p>[[collapsible show=&quot;inner&quot;]]<br />\ninner body</p></div></div></div></div><br />\n[[/collapsible]]</div>".to_owned(),
        ),
        (
            "swapped-blank-separated-control",
            SWAPPED_BLANK_SEPARATED.to_owned(),
            CENTER_NOBREAK.to_owned(),
        ),
        (
            "swap-then-blank-separated",
            format!("{SWAPPED}{SWAPPED_BLANK_SEPARATED}"),
            format!("{CENTER_BREAK}<br />\n{CENTER_NOBREAK}"),
        ),
        (
            "blank-separated-then-swap",
            format!("{SWAPPED_BLANK_SEPARATED}{SWAPPED}"),
            format!("{CENTER_NOBREAK}<br />\n{CENTER_BREAK}"),
        ),
    ];
    let mut failures = Vec::new();
    for (name, source, expected) in cases {
        let actual = render_wikidot(&source);
        if actual != expected {
            failures.push(format!("{name}: actual={actual:?} expected={expected:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
