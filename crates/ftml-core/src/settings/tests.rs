use super::{WikitextMode, WikitextSettings, default_true};
use crate::layout::Layout;

#[test]
fn headings_register_in_every_mode_by_default() {
    assert!(default_true());
    for mode in [
        WikitextMode::Page,
        WikitextMode::PageNav,
        WikitextMode::Draft,
        WikitextMode::ForumPost,
        WikitextMode::DirectMessage,
        WikitextMode::List,
    ] {
        assert!(
            WikitextSettings::from_mode(mode, Layout::Wikidot).register_headings_in_toc
        );
    }
}
