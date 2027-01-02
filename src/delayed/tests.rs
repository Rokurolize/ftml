use super::parse_list_pages_template;
use crate::layout::Layout;
use crate::settings::{WikitextMode, WikitextSettings};

#[test]
fn list_pages_template_exposes_ordered_sections_and_literal_spans() {
    let source = "before[[head]]H[[/head]] \n[[body]]B[[/body]] \n[[foot]]F[[/foot]]";
    let settings = WikitextSettings::from_mode(WikitextMode::List, Layout::Wikidot);
    let template = parse_list_pages_template(source, &settings);
    assert_eq!(
        template.head.as_ref().map(|range| &source[range.clone()]),
        Some("H")
    );
    assert_eq!(
        template.body.as_ref().map(|range| &source[range.clone()]),
        Some("B")
    );
    assert_eq!(
        template.foot.as_ref().map(|range| &source[range.clone()]),
        Some("F")
    );
    assert!(template.literal_ranges.is_empty());
    assert_eq!(template.body_for_rows(0).unwrap().repetitions, 0);
    assert_eq!(template.body_for_rows(4).unwrap().repetitions, 4);
}

#[test]
fn list_pages_template_without_pairs_keeps_the_input_literal() {
    let settings = WikitextSettings::from_mode(WikitextMode::List, Layout::Wikidot);
    let template = parse_list_pages_template("plain text", &settings);
    assert!(template.head.is_none());
    assert!(template.body.is_none());
    assert!(template.foot.is_none());
    assert!(template.literal_ranges.is_empty());
    assert!(template.body_for_rows(1).is_none());
}

#[test]
fn list_pages_template_ignores_markers_owned_by_code() {
    let source = "[[code]] [[body]]x[[/body]] [[/code]] [[body]]y[[/body]]";
    let settings = WikitextSettings::from_mode(WikitextMode::List, Layout::Wikidot);
    let template = parse_list_pages_template(source, &settings);
    assert_eq!(
        template.body.as_ref().map(|range| &source[range.clone()]),
        Some("y")
    );
    assert_eq!(template.literal_ranges.len(), 1);
}

#[test]
fn list_pages_template_recovers_sections_in_source_order() {
    let settings = WikitextSettings::from_mode(WikitextMode::List, Layout::Wikidot);
    for (source, expected) in [
        (
            "[[head]]H[[/head]] prose [[body]]B[[/body]] prose [[foot]]F[[/foot]]",
            (None, Some("B"), None, None),
        ),
        (
            "[[BODY]]B[[/Body]][[FOOT]]F[[/foot]][[head]]H[[/head]]",
            (None, Some("B"), Some("F"), None),
        ),
        (
            "[[head]]H[[/head]][[/HEAD]]\n[[body]]A[[/body]][[body]]B[[/body]][[foot]]F[[/foot]]",
            (Some("H"), Some("A"), None, Some("[[/HEAD]]")),
        ),
        (
            "[[head]]H[[/head]][[body]]A[[body]]B[[/body]]C[[/body]][[foot]]F[[/foot]]",
            (Some("H"), Some("A[[body]]B"), None, None),
        ),
        (
            "[[head]]H[[/head]][[body]][[/body]][[foot]]F",
            (Some("H"), Some(""), None, None),
        ),
        (
            "[[body]]B[[/body]][[foot]]F[[/foot]][[body]]C[[/body]]",
            (None, Some("B"), Some("F"), None),
        ),
        (
            "[[head]]H[[/head]][[body]]B[[foot]]F[[/foot]]",
            (None, None, None, None),
        ),
    ] {
        let template = parse_list_pages_template(source, &settings);
        let slice = |span: Option<std::ops::Range<usize>>| span.map(|span| &source[span]);
        assert_eq!(
            (
                slice(template.head.clone()),
                slice(template.body.clone()),
                slice(template.foot.clone()),
                slice(template.head_tail.clone()),
            ),
            expected,
            "{source}"
        );
        for rows in [0, 1, 4] {
            assert_eq!(
                template
                    .body_for_rows(rows)
                    .map(|body| (body.repetitions, &source[body.source_range])),
                expected.1.map(|body| (rows, body)),
                "{source}"
            );
        }
    }
}

#[test]
fn list_pages_template_literal_owners_leave_later_sections_active() {
    let settings = WikitextSettings::from_mode(WikitextMode::List, Layout::Wikidot);
    for source in [
        "[!-- [[body]]x[[/body]] --]",
        "@@[[body]]x[[/body]]@@",
        "@<[[body]]>@x@<[[/body]]>@",
        "{{ [[body]]x[[/body]] }}",
        "{{ @<}}>@ [[body]]x[[/body]] }}",
        "{{ {{ [[body]]x[[/body]] }}",
        "@@{{@@ {{ [[body]]x[[/body]] }}",
        "{{ [[body]]x[[/body]] }} {{ [[head]]y[[/head]] }}",
        "[[code]]\n[[body]]x[[/body]]\n[[/code]]",
        "[[raw]]\n[[body]]x[[/body]]\n[[/raw]]",
        "[[html]]\n[[body]]x[[/body]]\n[[/html]]",
    ] {
        let source = format!("界\n{source}\n[[body]]実[[/body]]");
        let template = parse_list_pages_template(&source, &settings);
        assert_eq!(
            template.body.map(|range| &source[range]),
            Some("実"),
            "{source}"
        );
        let hidden = source.find("[[body]]").unwrap();
        assert!(
            template
                .literal_ranges
                .iter()
                .any(|range| range.contains(&hidden)),
            "{source}"
        );
    }
}

#[test]
fn list_pages_template_closed_raw_block_owns_inner_sections() {
    let source = "[[raw]]\n[[body]]HIDDEN[[/body]]\n[[/raw]]\n[[body]]VISIBLE[[/body]]";
    let settings = WikitextSettings::from_mode(WikitextMode::List, Layout::Wikidot);
    let template = parse_list_pages_template(source, &settings);
    assert_eq!(
        template.body.as_ref().map(|range| &source[range.clone()]),
        Some("VISIBLE")
    );
}

#[cfg(feature = "html")]
#[test]
fn sealed_list_pages_fragment_owns_only_its_footnotes() {
    use super::{
        DelayedInput, InputSegment, SlotBindings, TextOrigin, parse_delayed_list,
    };
    use crate::data::PageInfo;
    use crate::render::Render;
    use crate::render::html::HtmlRender;

    let page = PageInfo::dummy();
    let mut list_settings =
        WikitextSettings::from_mode(WikitextMode::List, Layout::Wikidot);
    list_settings.register_headings_in_toc = false;
    for (source, count) in [
        (
            "[[toc]]\n+ Generated\n\n||~ A ||~ B[[footnote]]row note[[/footnote]]||\n|| 1 || 2 ||",
            1,
        ),
        (
            "[[toc]]\n+ Generated\n\n# row one\n# row two\n\n[[footnoteblock]]",
            0,
        ),
    ] {
        let input = DelayedInput::new(
            source,
            vec![InputSegment::text(0..source.len(), TextOrigin::Authored)],
        )
        .unwrap();
        let parsed = parse_delayed_list(&input, &page, &list_settings).unwrap();
        let bound = parsed
            .bind_with_settings(&SlotBindings::empty(), &list_settings)
            .unwrap();
        let fragment = bound.render_html(&page, &list_settings);
        assert_eq!(fragment.footnote_count(), count);
        assert_eq!(
            fragment
                .body()
                .matches("class=\"footnotes-footer\"")
                .count(),
            count
        );
        assert!(
            fragment.body().contains("<h1><span>Generated</span></h1>"),
            "{}",
            fragment.body()
        );
        assert!(!fragment.body().contains("toc0"), "{}", fragment.body());
        if count == 1 {
            assert!(
                fragment
                    .body()
                    .contains("B<sup class=\"footnoteref\"><a id=\"footnoteref-1\"")
            );
            assert!(fragment.body().contains("1</a></sup></th>"));
        } else {
            assert!(fragment.body().contains("<ol>"), "{}", fragment.body());
        }
    }

    let page_settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization =
        crate::tokenize("+ Outer\n\nOuter[[footnote]]outer note[[/footnote]]");
    let (outer, _) = crate::parse(&tokenization, &page, &page_settings).into();
    assert_eq!(outer.footnotes.len(), 1);
    let html = HtmlRender.render(&outer, &page, &page_settings).body;
    assert!(html.contains("toc0"));
    assert!(html.contains("outer note"));
}

#[cfg(feature = "html")]
#[test]
fn list_and_page_modes_align_inside_footnotes_at_the_adjacent_closer() {
    use crate::data::PageInfo;
    use crate::render::Render;
    use crate::render::html::HtmlRender;

    let source = "* item[[footnote]]note\n[[>]]\ncount: 2\n[[/>]][[/footnote]]";
    let page = PageInfo::dummy();
    let tokens = crate::tokenize(source);
    for mode in [WikitextMode::List, WikitextMode::Page] {
        let settings = WikitextSettings::from_mode(mode, Layout::Wikidot);
        let (tree, errors) = crate::parse(&tokens, &page, &settings).into();
        let html = HtmlRender.render(&tree, &page, &settings).body;
        assert!(
            html.contains("style=\"text-align: right;\""),
            "{mode:?}: {html}: {errors:#?}"
        );
        assert!(!html.contains("[[&gt;]]"), "{mode:?}: {html}");
        assert!(html.contains("count: 2"), "{mode:?}: {html}");
    }
}

#[test]
fn list_pages_default_row_follows_empty_and_code_owned_sections() {
    let settings = WikitextSettings::from_mode(WikitextMode::List, Layout::Wikidot);
    for (source, default_row) in [
        ("", true),
        ("[[body]] \n[[/body]]", true),
        ("[[code]]\n[[body]]hidden[[/body]]\n[[/code]]", false),
        ("[[code]]\n[[body]]hidden\n[[/code]]", false),
        (
            "[[code]]\n[[body]]hidden\n[[/code]]\n[[code]]\n[[/body]]\n[[/code]]",
            false,
        ),
        ("[!-- [[body]]hidden[[/body]] --]\nplain", false),
        (
            "[[code]]\n[[body]]hidden[[/body]]\n[[/code]]\n[[body]]active[[/body]]",
            false,
        ),
    ] {
        assert_eq!(
            parse_list_pages_template(source, &settings).uses_default_row(),
            default_row,
            "{source}"
        );
    }
}

#[test]
fn list_pages_template_unclosed_literals_own_section_markers_through_eof() {
    let settings = WikitextSettings::from_mode(WikitextMode::List, Layout::Wikidot);
    for source in [
        "[!--\n[[body]]HIDDEN[[/body]]",
        "[!-- first [!-- second\n[[body]]HIDDEN[[/body]]",
        "[[html]]\n[[body]]HIDDEN[[/body]]",
        "[[html]]\n[[body]]hidden[[/body]]\n[[/html]]",
        "[[raw]]\n[[/raw]]\n[[raw]]\n[[body]]hidden[[/body]]",
        "[[code]]\n[[head]]HIDDEN[[/head]]\n[[body]]HIDDEN[[/body]]\n[[foot]]HIDDEN[[/foot]]",
    ] {
        let template = parse_list_pages_template(source, &settings);
        assert!(template.body.is_none(), "{source}");
        assert!(template.head.is_none(), "{source}");
        assert!(template.foot.is_none(), "{source}");
    }
}

#[test]
fn list_pages_template_respects_disabled_html_block_ownership() {
    let mut settings = WikitextSettings::from_mode(WikitextMode::List, Layout::Wikidot);
    settings.enable_html_blocks = false;
    let source = "[[html]]\n[[body]]visible[[/body]]";
    let template = parse_list_pages_template(source, &settings);
    assert_eq!(
        template.body.as_ref().map(|range| &source[range.clone()]),
        Some("visible")
    );
    let malformed = "[[code\n[[body]]visible[[/body]]";
    assert_eq!(
        parse_list_pages_template(malformed, &settings)
            .body
            .as_ref()
            .map(|range| &malformed[range.clone()]),
        Some("visible")
    );
}

#[test]
fn settings_from_older_serialized_data_register_headings() {
    for mode in [
        WikitextMode::Page,
        WikitextMode::PageNav,
        WikitextMode::Draft,
        WikitextMode::ForumPost,
        WikitextMode::DirectMessage,
        WikitextMode::List,
    ] {
        let settings = WikitextSettings::from_mode(mode, Layout::Wikidot);
        assert!(settings.register_headings_in_toc);
        let mut value = serde_json::to_value(&settings).unwrap();
        assert!(
            value
                .as_object_mut()
                .unwrap()
                .remove("register-headings-in-toc")
                .is_some()
        );
        let old: WikitextSettings = serde_json::from_value(value).unwrap();
        assert!(old.register_headings_in_toc);
    }
}

#[test]
fn list_pages_recovery_requires_an_authored_module_closer() {
    use super::{
        DelayedInput, InputSegment, SlotBindings, TextOrigin, parse_delayed_list,
    };
    use crate::data::PageInfo;
    use crate::tree::Module;

    let source = "[[module ListPages name=\"unfinished]]\n[[/module]]";
    let closer = source.find("[[/module]]").unwrap();
    let input = DelayedInput::new(
        source,
        vec![
            InputSegment::text(0..closer, TextOrigin::Authored),
            InputSegment::text(closer..source.len(), TextOrigin::RuntimeScalar),
        ],
    )
    .unwrap();
    let page = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::List, Layout::Wikidot);
    let parsed = parse_delayed_list(&input, &page, &settings).unwrap();
    let bound = parsed.bind(&SlotBindings::empty()).unwrap();
    assert!(
        bound.module_invocations().iter().all(|item| {
            !matches!(item.module, Module::ListPages { legacy_tail, .. } if !legacy_tail.is_empty())
        }),
        "{parsed:?}"
    );
}
