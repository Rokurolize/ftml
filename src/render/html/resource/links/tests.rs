use super::*;
use std::collections::HashSet;

#[test]
fn url_policy_applies_to_file_image_attachment_and_link_paths() {
    let source = concat!(
        "[[file local.txt | Local]][[file blocked.txt | Blocked]]\n",
        "[[image https://example.test/direct.png link=\"/deny\"]]\n",
        "[[image allowed.png size=\"small\"]]\n",
        "[[image blocked.png size=\"small\"]]\n",
        "[javascript:void(0) Script] [/deny Unlinked]",
    );
    let default = render(source, Layout::Wikidot, &Policy::default()).body;
    assert!(!default.contains("javascript:void"), "{default}");
    let html = render(
        source,
        Layout::Wikidot,
        &Policy {
            urls: true,
            ..Policy::default()
        },
    )
    .body;
    for present in [
        "/local-policy",
        "/image-policy",
        "/display",
        "/original",
        "/link-policy",
        "Unlinked",
    ] {
        assert!(html.contains(present), "{present}: {html}");
    }
    for absent in ["/deny", "blocked.txt", "blocked.png", "javascript:"] {
        assert!(!html.contains(absent), "{absent}: {html}");
    }
}

#[test]
fn wikijump_image_policy_drops_denied_links_and_can_route_links() {
    let source = concat!(
        "[[image https://example.test/one.png link=\"/deny\"]]\n",
        "[[image https://example.test/two.png link=\"/rewrite\"]]\n",
        "[[image https://example.test/blocked.png]]",
    );
    let policy = Policy {
        urls: true,
        ..Policy::default()
    };
    let body = render(source, Layout::Wikijump, &policy).body;
    assert!(body.contains("href=\"/link-policy\""), "{body}");
    assert!(!body.contains("href=\"/deny\""), "{body}");
    assert_eq!(body.matches("src=\"/image-policy\"").count(), 2, "{body}");
}

#[test]
fn authored_anchor_and_image_links_obey_url_and_mail_policy_in_both_layouts() {
    let source = concat!(
        "[[a href=\"mailto:reader@example.test\"]]Mail[[/a]]\n",
        "[[a href=\"/deny\"]]Denied[[/a]]\n",
        "[[a href=\"/rewrite\"]]Rewritten[[/a]]\n",
        "[[a href=\"/rewrite-to-mail\"]]Rewritten mail[[/a]]\n",
        "[[image https://example.test/i.png link=\"mailto:reader@example.test\"]]\n",
        "[[image https://example.test/j.png link=\"/rewrite-to-mail\"]]",
    );
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        for no_mailto in [true, false] {
            let body = render(
                source,
                layout,
                &Policy {
                    urls: true,
                    no_mailto,
                    ..Policy::default()
                },
            )
            .body;
            assert_eq!(
                body.matches("mailto:").count(),
                if no_mailto { 0 } else { 4 },
                "{body}"
            );
            assert!(!body.contains("href=\"/deny\""), "{body}");
            assert!(body.contains("href=\"/link-policy\""), "{body}");
            assert!(body.contains("Denied</a>"), "{body}");
            assert_eq!(body.matches("<img").count(), 2, "{body}");
        }
    }
}

#[test]
fn marker_adjacent_email_respects_mail_policy() {
    let source = "**reader@example.test** [reader@example.test //Read//]";
    for (layout, class) in [
        (Layout::Wikidot, "wiki-email"),
        (Layout::Wikijump, "wj-email"),
    ] {
        let enabled = render(source, layout, &Policy::default()).body;
        assert!(enabled.contains(class), "{enabled}");
        let disabled = render(
            source,
            layout,
            &Policy {
                no_mailto: true,
                ..Policy::default()
            },
        )
        .body;
        assert!(!disabled.contains(class), "{disabled}");
        assert!(disabled.contains("reader@example.test"), "{disabled}");
        assert!(disabled.contains("Read"), "{disabled}");
    }
}

#[test]
fn code_replacements_and_denials_respect_the_legacy_allowlist_and_source_index() {
    let source = concat!(
        "[[code name=\"excluded\"]]first[[/code]]\n\n",
        "[[code name=\"allowed\"]]second[[/code]]\n\n",
        "[[code name=\"denied\"]]third[[/code]]\n\n",
        "[[code name=\"default\"]]fourth[[/code]]",
    );
    let info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let tokenization = crate::tokenize(source);
    let (tree, _) = crate::parse(&tokenization, &info, &settings).into();
    let allowlist = HashSet::from(["allowed".into(), "denied".into(), "default".into()]);
    let html = HtmlRender
        .render_with_handle_and_code_link_allowlist(
            &tree,
            &info,
            &settings,
            &Policy {
                urls: true,
                ..Policy::default()
            },
            Some(&allowlist),
        )
        .body;
    assert!(html.contains("href=\"/code-policy\""), "{html}");
    assert!(html.contains("/default\""), "{html}");
    assert!(
        !html.contains("/denied") && !html.contains("/excluded"),
        "{html}"
    );
    assert_eq!(html.matches("class=\"wj-code-link\"").count(), 2, "{html}");
    let missing = PageInfo {
        page: cow!(""),
        ..info
    };
    let html = HtmlRender
        .render_with_handle_and_code_link_allowlist(
            &tree,
            &missing,
            &settings,
            &Policy {
                urls: true,
                ..Policy::default()
            },
            Some(&allowlist),
        )
        .body;
    assert_eq!(html.matches("class=\"wj-code-link\"").count(), 1, "{html}");
    assert!(html.contains("href=\"/code-policy\""), "{html}");
}
