use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::Render;
use ftml::render::html::HtmlRender;
use ftml::render::text::TextRender;
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

const MALFORMED_SOURCES: &[&str] = &[
    "> [[footnote ",
    "[[footnote\n\u{2028}\n]]t\n\n:: [[collapsible]][[/collapsible]]y\n[[/footnote][[li]]lead\n| a ||\n|\n\n[*https://example.org ext2][[/li]]",
    "[[ul_]][[tabview]]\nintro\n> text\n: q : w\n[[li]]item _\n\n _[[/li]]\n[[div]]x[[/div]]\n\n _\nlast[[/li[[code]]]]\n[[/ul]]",
    "[[table]][[footnote\n\u{2029}\nblock]] [[table]]\n[[row]][[cell]]x[[/cell]][[/row]]\n[[/table]][[/table]]",
    "@@[[footnote\n\u{2028}\n]]nf[[/footnoul]]\n> [[li]]u\nx\n> y\n> [[/ul]]\0",
    "[[ul_]][[a href=\"0\" data-x//=\"0\"]]a0[[/a]]",
    "[/a[[footnote\\",
    "@\\\n@tfond\n[[ul]]\n[ text\n: q : w\n[[li]]item _\n\n _\n[[div]]x[[/div][[/li]]]\n\n _\nlast[[/li]]\n[[/ul]][li]]\n* i\n[[/li]]\n[[/ul]]\nEndi/[[@xags]]\\",
    "x[[footnote >> ff]]\nbody2\n[[/tab]]\n[[[[[x]]]/tabview]]]]\u{1}\na[[/foottoc]][!--",
    "[[a_ href=\"https://example.org\"]]\n* item A\n* item B\n[[!--[/[[footnote\n\u{200b}\n]]an_ class=\"x\"]]hello[[/span]]",
    "[[ul_]]\nintro\n> text\n: q : w\n[[li]]item _\n\n/span]][[/li]]] _\n> quote\n\ntail[[/li]]\n[[/ul]]",
    "[[s\n[[/table]]\nize 120%]][[span id]]=\"a\"]]\n[[a]]\n[[math]]\nx + 1\n[[/math]]\n[[/a]]\nAfter\0 math=]]\nA\n[[/=]]\n[[>]]\nB\n[[/>]]\n[[/span]][[/size]]",
    "[[footnote\n\u{a0}\n]]x naps[[\nclas1\n\nu2[[/LI]][[LI]]u3[[/LI]][[/UL]]\n\nparas=\"a\"]][[/span]]\ny[[/footnote]]",
    "[[footnote\\",
    "[\u{e9}[collapsible show=\"+S171\" hide=\"-H171\"]]\n* u179\n** uu179 [[span_ class=[reader@example.org [[$align$]]]\"s179\"]]y17]]\n\n[[a href=\"x\" class=\"@@x@@\"||| data-x=\"@@x@@\"]]x[[/a]]\n\n[[a href=\"y\" class=\"[!-- hi --]\" data-x\n\n@@\n@@\n@@\n@@\n\nb=\"[!-- ok --]\"]]y[[/a]]\n\n[9[[/span]",
    "[[form[[li**]]]]|\n[[[[footnote ",
    "[[span data-x//=\"0\"]]x[[/span]]",
    "[[div data-x//=\"0\"]]x[[/div]]",
    "> __a\n> [[gallery]]]\n> [[l+[[/a_]] lb\n> __",
    "[[div class=\"\\\n[[iframe x]]\n[!--\"]]\n\n`[[]]\n[[/ul]]\n\n[\n[[cell]]\n[footnoteblock]]ol]]`--]``\n[[/div]]",
    "> line1\n> line2\n> [[ul]]\n> [[gallery]]]]a[[/l",
    "> [[a href=\"#x\"]]\n> \n> [[gallery]]]]\n> [[li]]x\n[[html]]\n[[/li]]\n> [[/ul]]\n> [[/a]]",
    "[[ul_]]\nintro\n> text\n: q : w\n[[li]]\n**\na\n[[ul]]\n[[li]]\nx\n[[/li]]\n[[/ul]]\nb**\n[[/span]]]]item\n\nmore\n\n _\nevenmore[",
    "[[ul_]]\nintro\n> text\n: q : w\n[[li]][[dvi]ass=\"s2\"]]\nb\n[[/span]]]a\n\nb[[/div]]\n\nmore[[/li]]\n[[/ul]]",
    "[[note]]\n[[ul]]\n[[li]]\n[[span]]\n> [[u[li]]\n> [[tab\u{2029}view]]\n> [[tab A]]\n> [[tabview]]\n> [[tab A]]\n> [\n[[math]]\n[\n<span>\nul]]\n[/a]]\n[[a_]]  \n\ny\n[[/a]]> [[li]]\n> ||c||\n> [[/li]]\nfexpr TRUE >> | T2 | F2]] ; [[#ifexpr FALSE [[iftags ]]| T3 | F3]]> [[/ul]]\n> [class=\"outer\"]]A[[div_]]\n[[div_]]\n[[/div]]\n[[/div]]B[[/span]]\n\n[reader@example.org [[$DV$]]]tab]]\n> [[/tabview]]\n> [[\n{{\n/tab]]\n> [[/tab**view]]\n> [[/li]]\n> [[/ul]]\n[[/span]]\n[[/li]]\n[[/ul]]\n[[/note]]",
];

#[test]
fn malformed_sources_render_without_panicking() {
    let page_info = PageInfo {
        page: Cow::Borrowed("malformed-panic-regression"),
        category: None,
        site: Cow::Borrowed("sandbox"),
        title: Cow::Borrowed("Malformed panic regression"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    };
    for source in MALFORMED_SOURCES {
        for layout in [Layout::Wikidot, Layout::Wikijump] {
            for mode in [
                WikitextMode::Page,
                WikitextMode::PageNav,
                WikitextMode::Draft,
                WikitextMode::ForumPost,
                WikitextMode::DirectMessage,
                WikitextMode::List,
            ] {
                let settings = WikitextSettings::from_mode(mode, layout);
                let mut preprocessed = (*source).to_owned();
                ftml::preprocess_for_layout(&mut preprocessed, layout);
                let tokenization = ftml::tokenize(&preprocessed);
                let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
                let _ = HtmlRender.render(&tree, &page_info, &settings);
                let _ = TextRender.render(&tree, &page_info, &settings);
            }
        }
    }
}
