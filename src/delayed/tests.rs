use super::parse_list_pages_template;
use crate::layout::Layout;
use crate::settings::{WikitextMode, WikitextSettings};

#[test]
fn list_pages_template_exposes_ordered_sections_and_literal_spans() {
    let source =
        "before[[head]]H[[/head]]between[[body]]B[[/body]]after[[foot]]F[[/foot]]";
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
