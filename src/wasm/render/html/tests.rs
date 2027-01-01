use super::*;
use crate::layout::Layout;
use crate::settings::{WikitextMode, WikitextSettings as RustWikitextSettings};
use crate::tree::SyntaxTree as RustSyntaxTree;

#[test]
fn render_html_with_snapshot_accepts_serialized_snapshot_and_reports_invalid_json() {
    let syntax_tree = SyntaxTree {
        inner: Arc::new(RustSyntaxTree::default()),
    };
    let page_info = PageInfo {
        inner: Arc::new(crate::data::PageInfo::dummy()),
    };
    let settings = WikitextSettings {
        inner: Arc::new(RustWikitextSettings::from_mode(
            WikitextMode::Page,
            Layout::Wikidot,
        )),
    };
    assert!(
        render_html_with_snapshot(
            syntax_tree.clone(),
            page_info.clone(),
            settings.clone(),
            "{}".to_owned(),
        )
        .is_ok()
    );
    assert!(
        render_html_with_snapshot(syntax_tree, page_info, settings, "{".to_owned(),)
            .is_err()
    );
}
