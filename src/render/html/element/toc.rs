/*
 * render/html/element/toc.rs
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

use super::prelude::*;
use crate::tree::{
    Alignment, AttributeMap, FloatAlignment, LinkLabel, LinkLocation, LinkType,
    WIKIDOT_TOC_COLLAPSIBLE_NBSP_MARKER,
};

const WIKIDOT_TOC_RAW_SPACE_MARKER: char = '\u{E011}';
const WIKIDOT_TOC_TYPOGRAPHY_NBSP_MARKER: char = '\u{E012}';

pub fn render_table_of_contents(
    ctx: &mut HtmlContext,
    align: Option<Alignment>,
    attributes: &AttributeMap,
    label_spans: &[AttributeMap],
) {
    debug!("Creating table of contents");
    if ctx.layout().legacy() {
        render_wikidot_table_of_contents(ctx, align, attributes, label_spans);
        return;
    }
    let use_true_ids = ctx.settings().use_true_ids;

    let class_value = match align {
        None => "",
        Some(align) => FloatAlignment {
            align,
            float: true,
            recognized: true,
        }
        .wj_html_class(),
    };

    ctx.html()
        .div()
        .attr(attr!(
            "id" => "wj-toc"; if use_true_ids,
            "class" => class_value; if align.is_some();;
            attributes
        ))
        .inner(|ctx| {
            ctx.html()
                .div()
                .attr(attr!("id" => "wj-toc-action-bar"; if use_true_ids))
                .inner(|ctx| {
                    ctx.html().a().attr(attr!(
                        "href" => "javascript:;",
                        "onclick" => "WIKIJUMP.page.listeners.foldToc(event)",
                    ));
                });

            let table_of_contents_title = ctx
                .handle()
                .get_message(ctx.language(), "table-of-contents");

            ctx.html()
                .div()
                .attr(attr!("class" => "title"))
                .inner(|ctx| ctx.push_escaped_text(table_of_contents_title));

            ctx.html()
                .div()
                .attr(attr!("id" => "wj-toc-list"; if use_true_ids))
                .inner(|ctx| {
                    ctx.push_cached_table_of_contents(|ctx| {
                        let table_of_contents = ctx.table_of_contents();
                        render_elements(ctx, table_of_contents);
                    });
                });
        });
}

fn render_wikidot_table_of_contents(
    ctx: &mut HtmlContext,
    align: Option<Alignment>,
    attributes: &AttributeMap,
    label_spans: &[AttributeMap],
) {
    if align.is_none() {
        ctx.html()
            .table()
            .attr(attr!("style" => "margin:0; padding:0"))
            .inner(|ctx| {
                ctx.html().tr().inner(|ctx| {
                    ctx.html()
                        .table_cell(false)
                        .attr(attr!("style" => "margin:0; padding:0"))
                        .inner(|ctx| render_wikidot_toc_box(ctx, align, attributes, &[]));
                });
            });
    } else {
        render_wikidot_toc_box(ctx, align, attributes, label_spans);
    }
}

fn render_wikidot_toc_box(
    ctx: &mut HtmlContext,
    align: Option<Alignment>,
    attributes: &AttributeMap,
    label_spans: &[AttributeMap],
) {
    let class_value = align.map(|align| {
        FloatAlignment {
            align,
            float: true,
            recognized: true,
        }
        .wd_html_class()
    });
    ctx.html()
        .div()
        .attr(attr!(
            "id" => "toc",
            "class" => class_value.unwrap_or_default(); if class_value.is_some(),
        ))
        .inner(|ctx| {
            let fold_label = ctx.handle().get_message(ctx.language(), "toc-fold");
            let unfold_label = ctx.handle().get_message(ctx.language(), "toc-unfold");

            ctx.html()
                .div()
                .attr(attr!("id" => "toc-action-bar"))
                .inner(|ctx| {
                    render_with_label_spans(ctx, label_spans, &|ctx| {
                        ctx.html()
                            .a()
                            .attr(attr!(
                                "href" => "javascript:;",
                                "onclick" => "WIKIDOT.page.listeners.foldToc(event)",
                            ))
                            .contents(fold_label);
                        ctx.html()
                            .a()
                            .attr(attr!(
                                "style" => "display: none",
                                "href" => "javascript:;",
                                "onclick" => "WIKIDOT.page.listeners.unfoldToc(event)",
                            ))
                            .contents(unfold_label);
                    });
                });
            let title = match attributes.get().get("title") {
                Some(title) => title.as_ref(),
                None => ctx
                    .handle()
                    .get_message(ctx.language(), "table-of-contents"),
            };
            if label_spans.is_empty() {
                ctx.html()
                    .div()
                    .attr(attr!("class" => "title"))
                    .contents(title);
            } else {
                ctx.html()
                    .div()
                    .attr(attr!("class" => "title"))
                    .inner(|ctx| {
                        render_with_label_spans(ctx, label_spans, &|ctx| {
                            ctx.push_escaped_text(title);
                        });
                    });
            }
            ctx.html()
                .div()
                .attr(attr!("id" => "toc-list"))
                .inner(|ctx| {
                    ctx.push_cached_table_of_contents(|ctx| {
                        let table_of_contents = ctx.table_of_contents();
                        render_wikidot_toc_entries(ctx, table_of_contents, 1);
                    });
                });
        });
}

/// Wrap `body` in the given label spans, outermost first, the way live
/// Wikidot applies a crossing span/size scope to a floated table of
/// contents' chrome (opus-med-1 wf-sizespan ftoc family).
fn render_with_label_spans(
    ctx: &mut HtmlContext,
    label_spans: &[AttributeMap],
    body: &dyn Fn(&mut HtmlContext),
) {
    match label_spans.split_first() {
        Some((attributes, remaining)) => {
            ctx.html()
                .span()
                .attr(attr!(;; attributes))
                .inner(|ctx| render_with_label_spans(ctx, remaining, body));
        }
        None => body(ctx),
    }
}

fn render_wikidot_toc_entries(ctx: &mut HtmlContext, elements: &[Element], depth: usize) {
    for element in elements {
        let Element::List { items, .. } = element else {
            render_element(ctx, element);
            continue;
        };
        for item in items.iter() {
            match item {
                crate::tree::ListItem::Elements { elements, .. } => {
                    let style = format!("margin-left: {depth}em;");
                    ctx.html()
                        .div()
                        .attr(attr!("style" => &style))
                        .inner(|ctx| render_wikidot_toc_item_elements(ctx, elements));
                }
                crate::tree::ListItem::SubList { element } => {
                    render_wikidot_toc_entries(
                        ctx,
                        std::slice::from_ref(element.as_ref()),
                        depth + 1,
                    );
                }
            }
        }
    }
}

fn render_wikidot_toc_item_elements(ctx: &mut HtmlContext, elements: &[Element]) {
    for element in elements {
        if let Element::Link {
            ltype: LinkType::TableOfContents,
            link,
            label,
            target: None,
        } = element
            && let LinkLocation::Url(url) = link.as_ref()
            && let LinkLabel::Text(text) = label.as_ref()
        {
            ctx.html()
                .a()
                .attr_wikidot(attr!("href" => url.as_ref()))
                .inner(|ctx| render_wikidot_toc_entry_label(ctx, text));
        } else {
            render_element(ctx, element);
        }
    }
}

fn render_wikidot_toc_entry_label(ctx: &mut HtmlContext, text: &str) {
    for (index, part) in text.split(WIKIDOT_TOC_COLLAPSIBLE_NBSP_MARKER).enumerate() {
        if index > 0 {
            ctx.push_raw_str("&nbsp;");
        }
        if part.contains([
            WIKIDOT_TOC_RAW_SPACE_MARKER,
            WIKIDOT_TOC_TYPOGRAPHY_NBSP_MARKER,
        ]) {
            let mut start = 0;
            for (offset, ch) in part.char_indices() {
                let entity = match ch {
                    WIKIDOT_TOC_RAW_SPACE_MARKER => "&#32;",
                    WIKIDOT_TOC_TYPOGRAPHY_NBSP_MARKER => "&#160;",
                    _ => continue,
                };
                if start < offset {
                    ctx.push_escaped_text(&part[start..offset]);
                }
                ctx.push_raw_str(entity);
                start = offset + ch.len_utf8();
            }
            if start < part.len() {
                ctx.push_escaped_text(&part[start..]);
            }
        } else {
            ctx.push_escaped_text(part);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::output::HtmlOutput;
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Handle, Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::BibliographyList;

    #[test]
    fn table_of_contents_renders_aligned_class_ids_and_entries() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let toc_entries = [text!("Section & details")];
        let footnotes: [Vec<Element<'static>>; 0] = [];
        let bibliographies = BibliographyList::new();
        let mut ctx = HtmlContext::new(
            &page_info,
            &Handle,
            &settings,
            &toc_entries,
            &footnotes,
            &bibliographies,
            0,
        );
        let mut attributes = AttributeMap::new();
        assert!(attributes.insert("class", cow!("custom-toc")));

        render_table_of_contents(&mut ctx, Some(Alignment::Left), &attributes, &[]);

        let output = HtmlOutput::from(ctx);
        assert!(output.body.contains(r#"id="wj-toc""#));
        assert!(output.body.contains(r#"class="wj-float-left custom-toc""#));
        assert!(output.body.contains(r#"<div id="wj-toc-action-bar">"#));
        assert!(
            output
                .body
                .contains(r#"<div class="title">Table of Contents</div>"#)
        );
        assert!(
            output
                .body
                .contains(r#"<div id="wj-toc-list">Section &amp; details</div>"#)
        );
    }

    fn wikidot_toc_body_with_language(
        align: Option<Alignment>,
        attributes: &AttributeMap<'_>,
        language: &str,
    ) -> String {
        let mut page_info = PageInfo::dummy();
        page_info.language = cow!(language);
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let toc_entries: [Element<'static>; 0] = [];
        let footnotes: [Vec<Element<'static>>; 0] = [];
        let bibliographies = BibliographyList::new();
        let mut ctx = HtmlContext::new(
            &page_info,
            &Handle,
            &settings,
            &toc_entries,
            &footnotes,
            &bibliographies,
            0,
        );
        render_table_of_contents(&mut ctx, align, attributes, &[]);
        HtmlOutput::from(ctx).body
    }

    fn wikidot_toc_body(
        align: Option<Alignment>,
        attributes: &AttributeMap<'_>,
    ) -> String {
        wikidot_toc_body_with_language(align, attributes, "default")
    }

    #[test]
    fn wikidot_table_of_contents_uses_legacy_controls_and_default_title() {
        let mut attributes = AttributeMap::new();
        assert!(attributes.insert("id", cow!("u-contents")));

        let body = wikidot_toc_body(Some(Alignment::Right), &attributes);

        assert_eq!(
            body,
            concat!(
                r#"<div id="toc" class="floatright"><div id="toc-action-bar">"#,
                r#"<a href="javascript:;" onclick="WIKIDOT.page.listeners.foldToc(event)">Fold</a>"#,
                r#"<a style="display: none" href="javascript:;" onclick="WIKIDOT.page.listeners.unfoldToc(event)">Unfold</a>"#,
                r#"</div><div class="title">Table of Contents</div><div id="toc-list"></div></div>"#,
            ),
        );
    }

    #[test]
    fn wikidot_table_of_contents_localizes_fold_labels() {
        let attributes = AttributeMap::new();

        let ja = wikidot_toc_body_with_language(None, &attributes, "ja");
        assert!(
            ja.contains(
                r#"<a href="javascript:;" onclick="WIKIDOT.page.listeners.foldToc(event)">折り畳む</a>"#
            ),
            "{ja}"
        );
        assert!(
            ja.contains(
                r#"<a style="display: none" href="javascript:;" onclick="WIKIDOT.page.listeners.unfoldToc(event)">表示</a>"#
            ),
            "{ja}"
        );

        let en = wikidot_toc_body_with_language(None, &attributes, "en");
        assert!(
            en.contains(
                r#"<a href="javascript:;" onclick="WIKIDOT.page.listeners.foldToc(event)">Fold</a>"#
            ),
            "{en}"
        );
        assert!(
            en.contains(
                r#"<a style="display: none" href="javascript:;" onclick="WIKIDOT.page.listeners.unfoldToc(event)">Unfold</a>"#
            ),
            "{en}"
        );
    }

    #[test]
    fn wikidot_table_of_contents_uses_title_attribute() {
        let mut attributes = AttributeMap::new();
        assert!(attributes.insert("title", cow!("Contents")));

        let body = wikidot_toc_body(None, &attributes);

        assert!(
            body.contains(r#"<div class="title">Contents</div>"#),
            "{body}"
        );
        assert!(!body.contains("Table of Contents"), "{body}");
    }

    #[test]
    fn wikidot_table_of_contents_uses_empty_title_attribute() {
        let mut attributes = AttributeMap::new();
        assert!(attributes.insert("title", cow!("")));

        let body = wikidot_toc_body(None, &attributes);

        assert!(body.contains(r#"<div class="title"></div>"#), "{body}");
        assert!(!body.contains("Table of Contents"), "{body}");
    }

    #[test]
    fn wikidot_table_of_contents_escapes_title_attribute() {
        let mut attributes = AttributeMap::new();
        assert!(attributes.insert("title", cow!("目次 & <notes>")));

        let body = wikidot_toc_body(None, &attributes);

        assert!(
            body.contains(r#"<div class="title">目次 &amp; &lt;notes&gt;</div>"#),
            "{body}"
        );
    }

    #[test]
    fn wikidot_nonfloating_toc_uses_table_wrapper_and_flat_indented_entries() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = "[[toc]]\n+ One\n++ Two".to_owned();
        crate::preprocess(&mut source);
        let tokenization = crate::tokenize(&source);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{errors:#?}");
        assert!(
            html.starts_with(
                r#"<table style="margin:0; padding:0"><tr><td style="margin:0; padding:0"><div id="toc">"#,
            ),
            "{html}",
        );
        assert!(
            html.contains(
                r##"<div id="toc-list"><div style="margin-left: 1em;"><a href="#toc0">One</a></div><div style="margin-left: 2em;"><a href="#toc1">Two</a></div></div>"##,
            ),
            "{html}",
        );
    }

    #[test]
    fn repeated_table_of_contents_blocks_render_identical_inner_lists() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let toc_entries = [text!("Repeated & entry")];
        let footnotes: [Vec<Element<'static>>; 0] = [];
        let bibliographies = BibliographyList::new();
        let mut ctx = HtmlContext::new(
            &page_info,
            &Handle,
            &settings,
            &toc_entries,
            &footnotes,
            &bibliographies,
            0,
        );
        let attributes = AttributeMap::new();

        render_table_of_contents(&mut ctx, None, &attributes, &[]);
        render_table_of_contents(&mut ctx, None, &attributes, &[]);
        render_table_of_contents(&mut ctx, None, &attributes, &[]);

        let output = HtmlOutput::from(ctx);
        let toc_lists = output
            .body
            .match_indices(r#"<div id="wj-toc-list">"#)
            .map(|(start, marker)| {
                let list_start = start + marker.len();
                let list_end = output.body[list_start..]
                    .find("</div>")
                    .map(|offset| list_start + offset)
                    .expect("TOC list div should close");
                &output.body[list_start..list_end]
            })
            .collect::<Vec<_>>();

        assert_eq!(toc_lists.len(), 3);
        assert!(toc_lists.iter().all(|toc_list| *toc_list == toc_lists[0]));
    }

    fn render_wikidot(source: &str) -> String {
        use crate::data::ScoreValue;
        use crate::render::{Render, html::HtmlRender};
        use std::borrow::Cow;

        let page_info = PageInfo {
            page: Cow::Borrowed("wave46-toc"),
            category: None,
            site: Cow::Borrowed("sandbox-for-codex"),
            title: Cow::Borrowed("Test"),
            alt_title: None,
            score: ScoreValue::Integer(0),
            tags: Vec::new(),
            language: Cow::Borrowed("en"),
        };
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn issue_2764_case1_raw_space_heading_emits_numeric_space_entity_in_toc() {
        let html = render_wikidot("[[toc]]\n\n+ @@ @@\n\n+ Normal");
        assert!(
            html.contains(
                "<div style=\"margin-left: 1em;\"><a href=\"#toc0\">&#32;</a></div>"
            ),
            "{html}"
        );
        assert!(
            html.contains(
                "<div style=\"margin-left: 1em;\"><a href=\"#toc1\">Normal</a></div>"
            ),
            "{html}"
        );
    }

    #[test]
    fn issue_2764_case2_tabview_heading_typography_nbsp_emits_numeric_160_in_toc() {
        let html = render_wikidot(
            "[[tabview]]\n[[tab T1]]\n[[toc]]\n[[/tab]]\n[[tab T2]]\n+ Tab2 H\n[[/tab]]\n[[/tabview]]",
        );
        assert!(
            html.contains(
                "<div style=\"margin-left: 1em;\"><a href=\"#toc0\">Tab2&#160;H</a></div>"
            ),
            "{html}"
        );
    }

    #[test]
    fn refcorr128_i207_empty_numbered_headings_allocate_toc_ids_and_entries() {
        let html = render_wikidot(
            "[[toc title=\"\"]]\n\n[[f>toc title=\"Right & 'TOC'\"]]\n\n[[f<toc]]\n\n+ H1\n+* Unnumbered\n+ \n++ H2\n++++++ H6",
        );
        assert!(
            html.contains(
                "<div style=\"margin-left: 1em;\"><a href=\"#toc0\">H1</a></div>\
                 <div style=\"margin-left: 1em;\"><a href=\"#toc1\"></a></div>\
                 <div style=\"margin-left: 2em;\"><a href=\"#toc2\">H2</a></div>\
                 <div style=\"margin-left: 6em;\"><a href=\"#toc3\">H6</a></div>"
            ),
            "{html}"
        );
        assert!(
            html.contains("<h1 id=\"toc0\"><span>H1</span></h1>"),
            "{html}"
        );
        assert!(html.contains("<h1><span>Unnumbered</span></h1>"), "{html}");
        assert!(html.contains("<h1 id=\"toc1\"></h1>"), "{html}");
        assert!(
            html.contains("<h2 id=\"toc2\"><span>H2</span></h2>"),
            "{html}"
        );
        assert!(
            html.contains("<h6 id=\"toc3\"><span>H6</span></h6>"),
            "{html}"
        );

        let h2_shift = render_wikidot("[[toc]]\n\n++ \n+++ H3");
        assert!(
            h2_shift.contains(
                "<div style=\"margin-left: 2em;\"><a href=\"#toc0\"></a></div>\
                 <div style=\"margin-left: 3em;\"><a href=\"#toc1\">H3</a></div>"
            ),
            "{h2_shift}"
        );
        assert!(h2_shift.contains("<h2 id=\"toc0\"></h2>"), "{h2_shift}");
        assert!(
            h2_shift.contains("<h3 id=\"toc1\"><span>H3</span></h3>"),
            "{h2_shift}"
        );

        assert_eq!(render_wikidot("++ "), "<h2 id=\"toc0\"></h2>");

        assert_eq!(
            render_wikidot("+ A\n+ \n+ B"),
            "<h1 id=\"toc0\"><span>A</span></h1><h1 id=\"toc1\"></h1><h1 id=\"toc2\"><span>B</span></h1>"
        );
        assert_eq!(
            render_wikidot("+ \n++ Title"),
            "<h1 id=\"toc0\"></h1><h2 id=\"toc1\"><span>Title</span></h2>"
        );
        assert_eq!(render_wikidot("+ "), "<h1 id=\"toc0\"></h1>");
        assert_eq!(
            render_wikidot("before\n+ \nafter"),
            "<p>before</p><h1 id=\"toc0\"></h1><p>after</p>"
        );

        let notoc_ctrl = render_wikidot("[[toc]]\n\n+ H1\n+* \n++ H2");
        assert!(
            notoc_ctrl.contains(
                "<div style=\"margin-left: 1em;\"><a href=\"#toc0\">H1</a></div>\
                 <div style=\"margin-left: 2em;\"><a href=\"#toc1\">H2</a></div>"
            ),
            "{notoc_ctrl}"
        );
        assert!(
            notoc_ctrl.contains("<h1 id=\"toc0\"><span>H1</span></h1>"),
            "{notoc_ctrl}"
        );
        assert!(
            notoc_ctrl.contains("<h2 id=\"toc1\"><span>H2</span></h2>"),
            "{notoc_ctrl}"
        );
    }
}

#[cfg(test)]
mod targeted_toc_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::render::html::test_utils::context;

    #[test]
    fn toc_renders_non_list_and_non_link_entries() {
        let info = PageInfo::dummy();
        let mut ctx = context(&info);
        render_wikidot_toc_entries(&mut ctx, &[Element::Text(cow!("entry"))], 1);
        render_wikidot_toc_item_elements(&mut ctx, &[Element::Text(cow!("plain"))]);
        let output = crate::render::html::output::HtmlOutput::from(ctx);
        assert!(output.body.contains("entry"), "{}", output.body);
        assert!(output.body.contains("plain"), "{}", output.body);
    }
}
