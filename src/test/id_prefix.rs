/*
 * test/id_prefix.rs
 *
 * ftml - Library to parse Wikidot text
 * Copyright (C) 2019-2026 Wikijump Team
 *
 * This program is free software: you can redistribute it and/or modify
 * it under the terms of the GNU Affero General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 *
 * This program is distributed in the hope that it will be useful,
 * but WITHOUT ANY WARRANTY; without even the implied warranty of
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
 * GNU Affero General Public License for more details.
 *
 * You should have received a copy of the GNU Affero General Public License
 * along with this program. If not, see <http://www.gnu.org/licenses/>.
 */

use crate::data::{PageInfo, ScoreValue};
use crate::layout::Layout;
use crate::settings::{EMPTY_INTERWIKI, WikitextMode, WikitextSettings};
use crate::tree::{
    AttributeMap, CollapsibleElement, Container, ContainerType, Element, FileSource,
    ImageElement, ImageSource, LinkLabel, LinkLocation, LinkType, ListItem, ListType,
};
use std::borrow::Cow;

#[test]
fn isolate_user_ids() {
    macro_rules! cow {
        ($text:expr) => {
            Cow::Borrowed($text)
        };
    }

    macro_rules! text {
        ($text:expr) => {
            Element::Text(cow!($text))
        };
    }

    let page_info = PageInfo {
        page: cow!("isolated-user-id-test"),
        category: None,
        site: cow!("test"),
        title: cow!("test"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: vec![],
        language: cow!("default"),
    };

    let settings = WikitextSettings {
        mode: WikitextMode::Page,
        max_parse_bytes: None,
        max_work_units: None,
        list_pages_inline: false,
        register_headings_in_toc: true,
        layout: Layout::Wikijump,
        enable_page_syntax: true,
        enable_html_blocks: true,
        use_true_ids: true,
        isolate_user_ids: true,
        minify_css: false,
        allow_local_paths: true,
        interwiki: EMPTY_INTERWIKI.clone(),
    };

    macro_rules! test {
        ($wikitext:expr, $expected:expr $(,)?) => {{
            let mut text = str!($wikitext);

            crate::preprocess(&mut text);
            let tokens = crate::tokenize(&text);
            let result = crate::parse(&tokens, &page_info, &settings);
            let (tree, errors) = result.into();

            let actual = tree.elements;
            let expected = $expected;

            assert!(errors.is_empty(), "Errors produced during parsing!");
            assert_eq!(actual, expected, "Actual elements didn't match expected");
        }};
    }

    test!("", vec![]);

    test!(
        r#"[[# apple]] X"#,
        vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::AnchorName(cow!("u-apple")), text!(" "), text!("X"),],
            AttributeMap::new(),
        )))],
    );
    test!(
        r#"[[# u-apple]] X"#,
        vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::AnchorName(cow!("u-apple")), text!(" "), text!("X"),],
            AttributeMap::new(),
        )))],
    );

    test!(
        r#"[[target apple]] X"#,
        vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::AnchorName(cow!("u-apple")), text!(" "), text!("X"),],
            AttributeMap::new(),
        )))],
    );

    test!(
        r#"[#apple Jump]"#,
        vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::Link {
                ltype: LinkType::Anchor,
                link: Box::new(LinkLocation::Url(cow!("#u-apple"))),
                label: Box::new(LinkLabel::Text(cow!("Jump"))),
                target: None,
            }],
            AttributeMap::new(),
        )))],
    );
    test!(
        r#"[#u-apple Jump]"#,
        vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::Link {
                ltype: LinkType::Anchor,
                link: Box::new(LinkLocation::Url(cow!("#u-apple"))),
                label: Box::new(LinkLabel::Text(cow!("Jump"))),
                target: None,
            }],
            AttributeMap::new(),
        )))],
    );

    test!(
        r#"[[a id="apple"]]X[[/a]]"#,
        vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::Anchor {
                target: None,
                attributes: AttributeMap::from(btreemap! {
                    cow!("id") => cow!("u-apple"),
                }),
                elements: Box::new(vec![text!("X")]),
            }],
            AttributeMap::new(),
        )))],
    );
    test!(
        "[[a id=\"a\u{2003}b\"]]X[[/a]]",
        vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::Anchor {
                target: None,
                attributes: AttributeMap::from(btreemap! {
                    cow!("id") => cow!("u-a\u{2003}b"),
                }),
                elements: Box::new(vec![text!("X")]),
            }],
            AttributeMap::new(),
        )))],
    );
    test!(
        r#"[[a id="u-apple"]]X[[/a]]"#,
        vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::Anchor {
                target: None,
                attributes: AttributeMap::from(btreemap! {
                    cow!("id") => cow!("u-apple"),
                }),
                elements: Box::new(vec![text!("X")]),
            }],
            AttributeMap::new(),
        )))],
    );
    test!(
        r#"[[a id="u-u-apple"]]X[[/a]]"#,
        vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::Anchor {
                target: None,
                attributes: AttributeMap::from(btreemap! {
                    cow!("id") => cow!("u-u-apple"),
                }),
                elements: Box::new(vec![text!("X")]),
            }],
            AttributeMap::new(),
        )))],
    );

    test!(
        r#"[[image example.png class="apple" id="banana"]]"#,
        vec![Element::Image(Box::new(ImageElement {
            source: ImageSource::Direct(FileSource::File1 {
                file: cow!("example.png"),
            }),
            link: None,
            alignment: None,
            attributes: AttributeMap::from(btreemap! {
                cow!("class") => cow!("apple"),
                cow!("id") => cow!("u-banana"),
            }),
            target: None,
        }))],
    );
    test!(
        r#"[[image example.png class="u-apple" id="u-banana"]]"#,
        vec![Element::Image(Box::new(ImageElement {
            source: ImageSource::Direct(FileSource::File1 {
                file: cow!("example.png"),
            }),
            link: None,
            alignment: None,
            attributes: AttributeMap::from(btreemap! {
                cow!("class") => cow!("u-apple"),
                cow!("id") => cow!("u-banana"),
            }),
            target: None,
        }))],
    );

    test!(
        r#"[[div id="credit-view"]]X[[/div]]"#,
        vec![Element::Container(Box::new(Container::new(
            ContainerType::Div,
            vec![Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                vec![text!("X")],
                AttributeMap::new(),
            )))],
            AttributeMap::from(btreemap! {
                cow!("id") => cow!("u-credit-view"),
            }),
        )))],
    );

    test!(
        r#"[[ul id="apple"]] [[li id="u-banana"]]X[[/li]] [[/ul]]"#,
        vec![Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::from(btreemap! {
                cow!("id") => cow!("u-apple"),
            }),
            items: Box::new(vec![ListItem::Elements {
                attributes: AttributeMap::from(btreemap! {
                    cow!("id") => cow!("u-banana"),
                }),
                elements: Box::new(vec![text!("X")]),
            }]),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }],
    );
    test!(
        r#"[[ul id="u-apple"]] [[li id="banana"]]X[[/li]] [[/ul]]"#,
        vec![Element::List {
            ltype: ListType::Bullet,
            attributes: AttributeMap::from(btreemap! {
                cow!("id") => cow!("u-apple"),
            }),
            items: Box::new(vec![ListItem::Elements {
                attributes: AttributeMap::from(btreemap! {
                    cow!("id") => cow!("u-banana"),
                }),
                elements: Box::new(vec![text!("X")]),
            }]),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }],
    );

    test!(
        r#"[[ol id="apple"]] [[li id="u-banana"]]X[[/li]] [[/ol]]"#,
        vec![Element::List {
            ltype: ListType::Numbered,
            attributes: AttributeMap::from(btreemap! {
                cow!("id") => cow!("u-apple"),
            }),
            items: Box::new(vec![ListItem::Elements {
                attributes: AttributeMap::from(btreemap! {
                    cow!("id") => cow!("u-banana"),
                }),
                elements: Box::new(vec![text!("X")]),
            }]),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }],
    );
    test!(
        r#"[[ol id="u-apple"]] [[li id="banana"]]X[[/li]] [[/ol]]"#,
        vec![Element::List {
            ltype: ListType::Numbered,
            attributes: AttributeMap::from(btreemap! {
                cow!("id") => cow!("u-apple"),
            }),
            items: Box::new(vec![ListItem::Elements {
                attributes: AttributeMap::from(btreemap! {
                    cow!("id") => cow!("u-banana"),
                }),
                elements: Box::new(vec![text!("X")]),
            }]),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }],
    );

    test!(
        r#"[[radio vegetables class="apple" id="banana"]] Celery
[[radio vegetables class="u-cherry" id="u-durian"]] Lettuce"#,
        vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![
                Element::RadioButton {
                    name: Box::new(cow!("vegetables")),
                    checked: false,
                    attributes: AttributeMap::from(btreemap! {
                        cow!("class") => cow!("apple"),
                        cow!("id") => cow!("u-banana"),
                    }),
                },
                text!("Celery"),
                Element::LineBreak,
                Element::RadioButton {
                    name: Box::new(cow!("vegetables")),
                    checked: false,
                    attributes: AttributeMap::from(btreemap! {
                        cow!("class") => cow!("u-cherry"),
                        cow!("id") => cow!("u-durian"),
                    }),
                },
                text!("Lettuce"),
            ],
            AttributeMap::new(),
        )))],
    );
    test!(
        r#"[[checkbox class="apple" id="banana"]] Celery
[[checkbox class="u-cherry" id="u-durian"]] Lettuce"#,
        vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![
                Element::CheckBox {
                    checked: false,
                    attributes: AttributeMap::from(btreemap! {
                        cow!("class") => cow!("apple"),
                        cow!("id") => cow!("u-banana"),
                    }),
                },
                text!("Celery"),
                Element::LineBreak,
                Element::CheckBox {
                    checked: false,
                    attributes: AttributeMap::from(btreemap! {
                        cow!("class") => cow!("u-cherry"),
                        cow!("id") => cow!("u-durian"),
                    }),
                },
                text!("Lettuce"),
            ],
            AttributeMap::new(),
        )))],
    );

    test!(
        r#"[[collapsible class="apple" id="banana"]]X[[/collapsible]]"#,
        vec![Element::Collapsible(Box::new(CollapsibleElement {
            elements: vec![Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                vec![text!("X")],
                AttributeMap::new(),
            )))],
            unfolded_tail_start: None,
            wikidot_label_spans: Vec::new(),
            wikidot_bottom_label_spans: None,
            wikidot_block_open_elements: Vec::new(),
            attributes: AttributeMap::from(btreemap! {
                cow!("class") => cow!("apple"),
                cow!("id") => cow!("u-banana"),
            }),
            start_open: false,
            show_text: None,
            hide_text: None,
            show_top: true,
            show_bottom: false,
        }))],
    );
    test!(
        r#"[[collapsible class="u-apple" id="u-banana"]]X[[/collapsible]]"#,
        vec![Element::Collapsible(Box::new(CollapsibleElement {
            elements: vec![Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                vec![text!("X")],
                AttributeMap::new(),
            )))],
            unfolded_tail_start: None,
            wikidot_label_spans: Vec::new(),
            wikidot_bottom_label_spans: None,
            wikidot_block_open_elements: Vec::new(),
            attributes: AttributeMap::from(btreemap! {
                cow!("class") => cow!("u-apple"),
                cow!("id") => cow!("u-banana"),
            }),
            start_open: false,
            show_text: None,
            hide_text: None,
            show_top: true,
            show_bottom: false,
        }))],
    );

    test!(
        r#"[[toc id="apple"]]"#,
        vec![Element::TableOfContents {
            attributes: AttributeMap::from(btreemap! {
                cow!("id") => cow!("u-apple"),
            }),
            align: None,
            wikidot_label_spans: Box::new(Vec::new()),
        }],
    );
    test!(
        r#"[[toc id="u-apple"]]"#,
        vec![Element::TableOfContents {
            attributes: AttributeMap::from(btreemap! {
                cow!("id") => cow!("u-apple"),
            }),
            align: None,
            wikidot_label_spans: Box::new(Vec::new()),
        }],
    );

    test!(
        r#"[[iframe https://example.com/ id="apple"]]"#,
        vec![Element::Iframe {
            source: Some(Box::new(cow!(
                r#"[[iframe https://example.com/ id="apple"]]"#
            ))),
            attributes: AttributeMap::from(btreemap! {
                cow!("id") => cow!("u-apple"),
            }),
            url: Box::new(cow!("https://example.com/")),
        }],
    );
    test!(
        r#"[[iframe https://example.com/ id="u-apple"]]"#,
        vec![Element::Iframe {
            source: Some(Box::new(cow!(
                r#"[[iframe https://example.com/ id="u-apple"]]"#
            ))),
            attributes: AttributeMap::from(btreemap! {
                cow!("id") => cow!("u-apple"),
            }),
            url: Box::new(cow!("https://example.com/")),
        }],
    );
}

#[cfg(all(test, feature = "html"))]
#[test]
fn wikidot_user_id_strips_vt_and_ff_while_preserving_authored_prefix_order() {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    let render = |source: &str| {
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut text = source.to_owned();
        crate::preprocess_for_layout(&mut text, settings.layout);
        let tokenization = crate::tokenize(&text);
        let (tree, _) = crate::parse(&tokenization, &info, &settings).into();
        HtmlRender.render(&tree, &info, &settings).body
    };

    // span VT/FF stripping and mixed whitespace
    assert_eq!(
        render("[[span id=\"a\u{000b}b\"]]x[[/span]]"),
        r#"<p><span id="u-ab">x</span></p>"#,
    );
    assert_eq!(
        render("[[span id=\"a\u{000c}b\"]]x[[/span]]"),
        r#"<p><span id="u-ab">x</span></p>"#,
    );
    assert_eq!(
        render("[[span id=\"a \u{000b}\u{000c} b\"]]x[[/span]]"),
        r#"<p><span id="u-a b">x</span></p>"#,
    );
    assert_eq!(
        render("[[span id=\"\u{000b}a\"]]x[[/span]]"),
        r#"<p><span id="u-a">x</span></p>"#,
    );
    assert_eq!(
        render("[[span id=\"\u{000c}a\u{000c}\"]]x[[/span]]"),
        r#"<p><span id="u-a">x</span></p>"#,
    );
    assert_eq!(
        render("[[span id=\"\u{000b}\u{000c}\"]]x[[/span]]"),
        r#"<p><span id="u-">x</span></p>"#,
    );

    // authored u- prefix check runs before VT/FF stripping
    assert_eq!(
        render("[[span id=\"\u{000b}u-a\"]]x[[/span]]"),
        r#"<p><span id="u-u-a">x</span></p>"#,
    );
    assert_eq!(
        render("[[span id=\"\u{000c}u-a\"]]x[[/span]]"),
        r#"<p><span id="u-u-a">x</span></p>"#,
    );
    assert_eq!(
        render("[[span id=\"u-a\u{000b}b\"]]x[[/span]]"),
        r#"<p><span id="u-ab">x</span></p>"#,
    );
    assert_eq!(
        render("[[span id=\"  u-x\"]]x[[/span]]"),
        r#"<p><span id="u- u-x">x</span></p>"#,
    );

    // div, anchor, and advanced table share the same user-id VT/FF stripping
    assert_eq!(
        render("[[div id=\"\u{000b}u-a\"]]\nx\n[[/div]]"),
        "<div id=\"u-u-a\"><p>x</p></div>",
    );
    assert_eq!(
        render("[[a id=\"\u{000b}u-x\"]]x[[/a]]"),
        r#"<p><a id="u-u-x" href="">x</a></p>"#,
    );
    assert_eq!(
        render("[[a id=\"u-a\u{000b}b\"]]x[[/a]]"),
        r#"<p><a id="u-ab" href="">x</a></p>"#,
    );
    assert_eq!(
        render("[[a id=\"  u-x\"]]x[[/a]]"),
        r#"<p><a id="u- u-x" href="">x</a></p>"#,
    );
    assert_eq!(
        render(
            "[[table id=\"a\u{000b}b\" class=\"a\u{000b}b\" data-x=\"a\u{000b}b\"]]\n[[row id=\"\u{000b}a\u{000b}\"]]\n[[cell id=\"\u{000b}\u{000c}\"]]X[[/cell]]\n[[/row]]\n[[/table]]"
        ),
        "<table id=\"u-ab\" class=\"ab\" data-x=\"ab\">\n<tr id=\"u-a\">\n<td id=\"u-\">X</td>\n</tr>\n</table>",
    );
}
