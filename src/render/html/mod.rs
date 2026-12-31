/*
 * render/html/mod.rs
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

#[macro_use]
mod attributes;
mod builder;
mod context;
pub(crate) mod element;
mod escape;
mod meta;
mod output;
mod random;
mod render;
#[cfg(test)]
mod test_utils;
#[cfg(test)]
#[path = "../../../verification/render/walk/trees.rs"]
mod verify_walks;

pub use self::meta::{HtmlMeta, HtmlMetaType};
pub use self::output::{
    EmbedVideoRequirement, GalleryRequirement, HtmlOutput, HtmlResourceRequirement,
    SocialRequirement, StandaloneButtonRequirement, WikidotTabViewRequirement,
};

use self::context::HtmlContext;
use self::element::{
    preregister_wikidot_equations, preregister_wikidot_tabview_navs, render_element,
    render_elements,
};
use crate::data::PageInfo;
use crate::render::{
    Handle, LegacyResolverHandle, PageExistenceResolver, Render, RenderHandle,
    UserInfoResolver,
};
use crate::settings::WikitextSettings;
use crate::tree::{
    Element, SyntaxTree, run_on_bounded_tree_stack, tree_requires_bounded_tree_stack,
};
use std::collections::HashSet;

#[derive(Debug)]
pub struct HtmlRender;

impl HtmlRender {
    pub fn render_with_page_existence(
        &self,
        tree: &SyntaxTree,
        page_info: &PageInfo,
        settings: &WikitextSettings,
        page_existence: &dyn PageExistenceResolver,
    ) -> HtmlOutput {
        self.render_with_resolvers(tree, page_info, settings, page_existence, &Handle)
    }

    /// Renders HTML with page-existence resolution and a code-link allowlist.
    ///
    /// See [`Self::render_with_resolvers_and_code_link_allowlist`] for the
    /// allowlist contract.
    pub fn render_with_page_existence_and_code_link_allowlist(
        &self,
        tree: &SyntaxTree,
        page_info: &PageInfo,
        settings: &WikitextSettings,
        page_existence: &dyn PageExistenceResolver,
        allowed_code_link_names: Option<&HashSet<String>>,
    ) -> HtmlOutput {
        self.render_with_resolvers_and_code_link_allowlist(
            tree,
            page_info,
            settings,
            page_existence,
            &Handle,
            allowed_code_link_names,
        )
    }

    pub fn render_with_user_info(
        &self,
        tree: &SyntaxTree,
        page_info: &PageInfo,
        settings: &WikitextSettings,
        user_info: &dyn UserInfoResolver,
    ) -> HtmlOutput {
        self.render_with_resolvers(tree, page_info, settings, &Handle, user_info)
    }

    /// Renders HTML with user resolution and a code-link allowlist.
    ///
    /// See [`Self::render_with_resolvers_and_code_link_allowlist`] for the
    /// allowlist contract.
    pub fn render_with_user_info_and_code_link_allowlist(
        &self,
        tree: &SyntaxTree,
        page_info: &PageInfo,
        settings: &WikitextSettings,
        user_info: &dyn UserInfoResolver,
        allowed_code_link_names: Option<&HashSet<String>>,
    ) -> HtmlOutput {
        self.render_with_resolvers_and_code_link_allowlist(
            tree,
            page_info,
            settings,
            &Handle,
            user_info,
            allowed_code_link_names,
        )
    }

    /// Renders HTML with a caller-supplied allowlist of normalized code-link
    /// names.
    ///
    /// See [`Self::render_with_resolvers_and_code_link_allowlist`] for the
    /// allowlist contract.
    pub fn render_with_code_link_allowlist(
        &self,
        tree: &SyntaxTree,
        page_info: &PageInfo,
        settings: &WikitextSettings,
        allowed_code_link_names: Option<&HashSet<String>>,
    ) -> HtmlOutput {
        self.render_with_resolvers_and_code_link_allowlist(
            tree,
            page_info,
            settings,
            &Handle,
            &Handle,
            allowed_code_link_names,
        )
    }

    pub fn render_with_resolvers(
        &self,
        tree: &SyntaxTree,
        page_info: &PageInfo,
        settings: &WikitextSettings,
        page_existence: &dyn PageExistenceResolver,
        user_info: &dyn UserInfoResolver,
    ) -> HtmlOutput {
        self.render_with_resolvers_and_code_link_allowlist(
            tree,
            page_info,
            settings,
            page_existence,
            user_info,
            None,
        )
    }

    /// Renders HTML using a unified synchronous [`RenderHandle`].
    pub fn render_with_handle(
        &self,
        tree: &SyntaxTree,
        page_info: &PageInfo,
        settings: &WikitextSettings,
        handle: &dyn RenderHandle,
    ) -> HtmlOutput {
        self.render_with_handle_and_code_link_allowlist(
            tree, page_info, settings, handle, None,
        )
    }

    /// Renders HTML with caller-supplied resolvers and an allowlist of
    /// normalized code-link names.
    ///
    /// `None` preserves standalone source-order ownership exactly. For `Some`,
    /// the existing validity, mode, link-argument, page-slug, and ownership
    /// gates remain in force; when they permit a link, the allowlist is checked
    /// before the name is claimed. The caller is responsible for omitting
    /// include-contributed or collision-unsafe names; omitting a collided name
    /// fails closed and suppresses the link on every copy.
    pub fn render_with_resolvers_and_code_link_allowlist(
        &self,
        tree: &SyntaxTree,
        page_info: &PageInfo,
        settings: &WikitextSettings,
        page_existence: &dyn PageExistenceResolver,
        user_info: &dyn UserInfoResolver,
        allowed_code_link_names: Option<&HashSet<String>>,
    ) -> HtmlOutput {
        let handle = LegacyResolverHandle::new(page_existence, user_info);
        self.render_with_handle_and_code_link_allowlist(
            tree,
            page_info,
            settings,
            &handle,
            allowed_code_link_names,
        )
    }

    /// Renders HTML using a unified synchronous [`RenderHandle`] and an
    /// allowlist of normalized code-link names.
    ///
    /// See [`Self::render_with_resolvers_and_code_link_allowlist`] for the
    /// allowlist contract.
    pub fn render_with_handle_and_code_link_allowlist(
        &self,
        tree: &SyntaxTree,
        page_info: &PageInfo,
        settings: &WikitextSettings,
        handle: &dyn RenderHandle,
        allowed_code_link_names: Option<&HashSet<String>>,
    ) -> HtmlOutput {
        if tree_requires_bounded_tree_stack(tree) {
            run_on_bounded_tree_stack("ftml-html-render", || {
                self.render_with_handle_on_current_stack(
                    tree,
                    page_info,
                    settings,
                    handle,
                    allowed_code_link_names,
                )
            })
        } else {
            self.render_with_handle_on_current_stack(
                tree,
                page_info,
                settings,
                handle,
                allowed_code_link_names,
            )
        }
    }

    fn render_with_handle_on_current_stack(
        &self,
        tree: &SyntaxTree,
        page_info: &PageInfo,
        settings: &WikitextSettings,
        handle: &dyn RenderHandle,
        allowed_code_link_names: Option<&HashSet<String>>,
    ) -> HtmlOutput {
        debug!(
            "Rendering HTML (site {}, page {}, category {})",
            page_info.site.as_ref(),
            page_info.page.as_ref(),
            match &page_info.category {
                Some(category) => category.as_ref(),
                None => "_default",
            },
        );

        let mut ctx = HtmlContext::with_handle_and_code_link_allowlist(
            page_info,
            handle,
            settings,
            &tree.table_of_contents,
            &tree.footnotes,
            &tree.bibliographies,
            &tree.code_blocks,
            tree.wikitext_len,
            allowed_code_link_names,
        );
        ctx.set_module_invocations(tree.module_invocations(settings.layout));

        if settings.layout.legacy() {
            preregister_wikidot_equations(&mut ctx, tree);
            preregister_wikidot_tabview_navs(&mut ctx, tree);
        }
        render_contents(&mut ctx, tree);
        ctx.into()
    }
}

impl Render for HtmlRender {
    type Output = HtmlOutput;

    fn render(
        &self,
        tree: &SyntaxTree,
        page_info: &PageInfo,
        settings: &WikitextSettings,
    ) -> HtmlOutput {
        self.render_with_handle(tree, page_info, settings, &Handle)
    }
}

fn render_contents(ctx: &mut HtmlContext, tree: &SyntaxTree) {
    render_elements(ctx, &tree.elements);

    if tree.needs_footnote_block {
        info!("Page needs footnote but one was not manually included, adding");
        render_element(
            ctx,
            &Element::FootnoteBlock {
                title: None,
                hide: false,
                wikidot_wrappers: Box::new(Vec::new()),
                wikidot_inline_suffix: false,
                wikidot_inline_prefix: false,
                wikidot_tail_attached: false,
                wikidot_head_attached: false,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::UserInfo;
    use crate::layout::Layout;
    use crate::render::UserInfoResolver;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::Element;

    struct CanonicalUser;

    impl UserInfoResolver for CanonicalUser {
        fn user_info(&self, name: &str) -> Option<UserInfo<'static>> {
            (name == "SYSTEM").then(|| {
                let mut info = UserInfo::dummy();
                info.user_id = 42;
                info.user_slug = cow!("system");
                info.user_name = cow!("system");
                info.user_profile_url = cow!("http://www.wikidot.com/user:info/system");
                info
            })
        }
    }

    #[test]
    fn html_render_collects_style_elements_without_emitting_body_style_tags() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tree = SyntaxTree {
            elements: vec![
                Element::Style(cow!(".first { color: red; }")),
                Element::Text(cow!("body")),
                Element::Style(cow!(".second { color: blue; }")),
            ],
            ..SyntaxTree::default()
        };

        let output = HtmlRender.render(&tree, &page_info, &settings);

        assert_eq!(
            output.styles,
            vec![
                ".first{color:red}".to_owned(),
                ".second{color:#00f}".to_owned(),
            ],
        );
        assert_eq!(output.body, "body");
    }

    #[test]
    fn wikidot_user_render_uses_resolved_canonical_identity() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tree = SyntaxTree {
            elements: vec![Element::User {
                name: Box::new(cow!("SYSTEM")),
                show_avatar: false,
            }],
            ..SyntaxTree::default()
        };

        let output = HtmlRender.render_with_resolvers(
            &tree,
            &page_info,
            &settings,
            &Handle,
            &CanonicalUser,
        );

        assert_eq!(
            output.body,
            r#"<span class="printuser"><a href="http://www.wikidot.com/user:info/system" onclick="WIKIDOT.page.listeners.userInfo(42); return false;">system</a></span>"#,
        );
    }

    #[test]
    fn wikidot_user_resolver_can_match_the_original_unicode_display_name() {
        struct UnicodeUser;
        impl UserInfoResolver for UnicodeUser {
            fn user_info(&self, name: &str) -> Option<UserInfo<'static>> {
                if name == "Éclair" {
                    CanonicalUser.user_info("SYSTEM")
                } else {
                    None
                }
            }
        }
        let tree = SyntaxTree {
            elements: vec![Element::User {
                name: Box::new(cow!("Éclair")),
                show_avatar: false,
            }],
            ..SyntaxTree::default()
        };
        let output = HtmlRender.render_with_resolvers(
            &tree,
            &PageInfo::dummy(),
            &WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot),
            &Handle,
            &UnicodeUser,
        );
        assert!(output.body.contains("userInfo(42)"));
    }

    #[test]
    fn wikidot_avatar_karma_image_preserves_live_http_url() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tree = SyntaxTree {
            elements: vec![Element::User {
                name: Box::new(cow!("SYSTEM")),
                show_avatar: true,
            }],
            ..SyntaxTree::default()
        };

        let output = HtmlRender.render_with_resolvers(
            &tree,
            &page_info,
            &settings,
            &Handle,
            &CanonicalUser,
        );

        assert!(
            output.body.contains(
                "background-image:url(http://www.wikidot.com/userkarma.php?u=42)"
            ),
            "{}",
            output.body,
        );
    }

    struct HttpsAvatarUser;

    impl UserInfoResolver for HttpsAvatarUser {
        fn user_info(&self, name: &str) -> Option<UserInfo<'static>> {
            CanonicalUser.user_info(name).map(|mut info| {
                info.user_avatar_data = cow!(
                    "https://www.wikidot.com/avatar.php?userid=42&amp;size=small&amp;timestamp=1791147832"
                );
                info
            })
        }
    }

    #[test]
    fn wikidot_avatar_karma_image_follows_the_avatar_base() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tree = SyntaxTree {
            elements: vec![Element::User {
                name: Box::new(cow!("SYSTEM")),
                show_avatar: true,
            }],
            ..SyntaxTree::default()
        };

        let output = HtmlRender.render_with_resolvers(
            &tree,
            &page_info,
            &settings,
            &Handle,
            &HttpsAvatarUser,
        );

        assert!(
            output.body.contains(concat!(
                r#"src="https://www.wikidot.com/avatar.php?userid=42&amp;amp;size=small&amp;amp;timestamp=1791147832" "#,
                r#"alt="system" style="background-image:url(https://www.wikidot.com/userkarma.php?u=42)""#,
            )),
            "{}",
            output.body,
        );
    }

    #[test]
    fn page_language_localizes_default_footnote_heading() {
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tree = SyntaxTree {
            elements: vec![Element::Footnote(1.into())],
            footnotes: vec![vec![Element::Text(cow!("note body"))]],
            needs_footnote_block: true,
            ..SyntaxTree::default()
        };

        for language in ["ja", "ja-JP"] {
            let mut page_info = PageInfo::dummy();
            page_info.language = cow!(language);
            let output = HtmlRender.render(&tree, &page_info, &settings);

            assert!(output.body.contains("<div class=\"wj-title\">脚注</div>"));
            assert!(output.body.contains("aria-label=\"脚注 1.\""));
            assert!(!output.body.contains(">Footnotes<"));
        }
    }

    #[test]
    fn english_footnote_output_is_unchanged() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tree = SyntaxTree {
            elements: vec![Element::Footnote(1.into())],
            footnotes: vec![vec![Element::Text(cow!("note body"))]],
            needs_footnote_block: true,
            ..SyntaxTree::default()
        };

        let output = HtmlRender.render(&tree, &page_info, &settings);

        assert!(
            output
                .body
                .contains("<div class=\"wj-title\">Footnotes</div>")
        );
        assert!(output.body.contains("aria-label=\"Footnote 1.\""));
    }

    #[test]
    fn wikidot_footnotes_use_the_live_legacy_dom() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tree = SyntaxTree {
            elements: vec![Element::Footnote(1.into())],
            footnotes: vec![vec![Element::Text(cow!("note body"))]],
            needs_footnote_block: true,
            ..SyntaxTree::default()
        };

        let output = HtmlRender.render(&tree, &page_info, &settings);

        assert_eq!(
            output.body,
            concat!(
                "<sup class=\"footnoteref\"><a id=\"footnoteref-1\" href=\"javascript:;\" class=\"footnoteref\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnote-1')\">1</a></sup>",
                "<div class=\"footnotes-footer\"><div class=\"title\">Footnotes</div>",
                "<div class=\"footnote-footer\" id=\"footnote-1\"><a href=\"javascript:;\" onclick=\"WIKIDOT.page.utils.scrollToReference('footnoteref-1')\">1</a>. note body</div></div>",
            ),
        );
    }
}

#[cfg(test)]
mod targeted_tests {
    use super::*;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn allowlist_convenience_entrypoints_render_empty_trees() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tree = SyntaxTree::default();
        let allowed = HashSet::new();
        let _ = HtmlRender.render_with_page_existence_and_code_link_allowlist(
            &tree,
            &page_info,
            &settings,
            &Handle,
            Some(&allowed),
        );
        let _ = HtmlRender.render_with_user_info_and_code_link_allowlist(
            &tree,
            &page_info,
            &settings,
            &Handle,
            Some(&allowed),
        );
        let _ = HtmlRender.render_with_code_link_allowlist(
            &tree,
            &page_info,
            &settings,
            Some(&allowed),
        );
    }

    #[test]
    fn render_with_handle_and_code_link_allowlist_gates_named_code_links() {
        use crate::render::{
            ModuleRenderer, PageExistenceResolver, ResourcePolicyResolver,
            UserInfoResolver,
        };

        struct ProbeHandle;
        impl PageExistenceResolver for ProbeHandle {
            fn page_exists(&self, _site: &str, _page: &str) -> bool {
                false
            }
        }
        impl UserInfoResolver for ProbeHandle {
            fn user_info(&self, _name: &str) -> Option<crate::data::UserInfo<'static>> {
                None
            }
        }
        impl ModuleRenderer for ProbeHandle {}
        impl ResourcePolicyResolver for ProbeHandle {}

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tokenization = crate::tokenize(r#"[[code name="Alpha Block"]]x[[/code]]"#);
        let (mut tree, errors) =
            crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:#?}");
        tree.elements.insert(
            0,
            Element::Link {
                ltype: crate::tree::LinkType::Page,
                link: Box::new(crate::tree::LinkLocation::Page(
                    crate::data::PageRef::page_only("missing"),
                )),
                label: Box::new(crate::tree::LinkLabel::Title(cow!("missing"))),
                target: None,
            },
        );
        tree.elements.insert(
            1,
            Element::User {
                name: Box::new(cow!("nobody")),
                show_avatar: false,
            },
        );

        let empty = HashSet::new();
        let suppressed = HtmlRender.render_with_handle_and_code_link_allowlist(
            &tree,
            &page_info,
            &settings,
            &ProbeHandle,
            Some(&empty),
        );
        assert!(
            !suppressed.body.contains("wj-code-link"),
            "{}",
            suppressed.body
        );

        let allowed = HashSet::from(["alpha-block".to_owned()]);
        let present = HtmlRender.render_with_handle_and_code_link_allowlist(
            &tree,
            &page_info,
            &settings,
            &ProbeHandle,
            Some(&allowed),
        );
        assert!(
            present
                .body
                .contains(r#"href="/local--code/some-page/alpha-block""#),
            "{}",
            present.body,
        );
    }

    #[test]
    fn render_with_handle_dispatches_module_outcomes_and_context_metadata() {
        use crate::data::{Backlinks, PageRef, UserInfo};
        use crate::render::{
            ModuleInvocationId, ModuleRenderContext, ModuleRenderOutcome, ModuleRenderer,
            PageExistenceResolver, ResourcePolicyResolver, UserInfoResolver,
        };
        use crate::tree::{
            AttributeMap, Bibliography, BibliographyList, Container, ContainerType,
            LinkLabel, LinkLocation, LinkType, Module,
        };
        use std::sync::Mutex;

        struct RecordingHandle {
            seen: Mutex<Vec<(ModuleInvocationId, &'static str, bool, bool)>>,
        }

        impl PageExistenceResolver for RecordingHandle {
            fn page_exists(&self, _site: &str, _page: &str) -> bool {
                true
            }
        }

        impl UserInfoResolver for RecordingHandle {
            fn user_info(&self, _name: &str) -> Option<UserInfo<'static>> {
                None
            }
        }

        impl ResourcePolicyResolver for RecordingHandle {}

        impl ModuleRenderer for RecordingHandle {
            fn render_module(
                &self,
                module: &Module<'_>,
                ctx: &mut ModuleRenderContext<'_>,
            ) -> ModuleRenderOutcome {
                self.seen.lock().unwrap().push((
                    ctx.invocation_id(),
                    module.name(),
                    ctx.inside_footnote(),
                    ctx.inside_bibliography(),
                ));
                match module {
                    Module::Rate { .. } => {
                        ctx.push_style(".rate{display:block}".to_owned());
                        ctx.push_meta(HtmlMeta {
                            tag_type: HtmlMetaType::Name,
                            name: "rate".to_owned(),
                            value: "enabled".to_owned(),
                        });
                        let mut links = Backlinks::new();
                        links.internal_links.push(PageRef::page_only("rate-target"));
                        ctx.extend_backlinks(&links);
                        ModuleRenderOutcome::Html(
                            r#"<div class="page-rate-widget-box"></div>"#.to_owned(),
                        )
                    }
                    Module::Redirect { .. } => ModuleRenderOutcome::Empty,
                    _ => ModuleRenderOutcome::Unhandled,
                }
            }
        }

        let mut bib = Bibliography::new();
        bib.add(
            cow!("ref1"),
            vec![Element::Module(Box::new(Module::Redirect {
                destination: Some(cow!("dest")),
            }))],
        );
        let mut bibliographies = BibliographyList::new();
        bibliographies.push(bib);

        let tree = SyntaxTree {
            elements: vec![
                Element::Container(Box::new(Container::new(
                    ContainerType::Span,
                    vec![Element::Module(Box::new(Module::rate()))],
                    AttributeMap::new(),
                ))),
                Element::BibliographyBlock {
                    index: 0,
                    title: None,
                    hide: false,
                },
                Element::Module(Box::new(Module::Runtime {
                    name: cow!("NoSuchCustom"),
                    arguments: Vec::new(),
                    body: cow!(""),
                })),
                Element::Module(Box::new(Module::Backlinks { page: None })),
                Element::Link {
                    ltype: LinkType::Page,
                    link: Box::new(LinkLocation::Page(PageRef::page_only("exists"))),
                    label: Box::new(LinkLabel::Title(cow!("exists"))),
                    target: None,
                },
                Element::User {
                    name: Box::new(cow!("nobody")),
                    show_avatar: false,
                },
            ],
            footnotes: vec![vec![Element::Module(Box::new(Module::rate()))]],
            needs_footnote_block: true,
            bibliographies,
            ..SyntaxTree::default()
        };

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let expected_invocations: Vec<_> = tree
            .module_invocations(settings.layout)
            .into_iter()
            .map(|item| {
                (
                    item.id,
                    item.module.name(),
                    item.inside_footnote,
                    item.inside_bibliography,
                )
            })
            .collect();
        let handle = RecordingHandle {
            seen: Mutex::new(Vec::new()),
        };

        let output = HtmlRender.render_with_handle(&tree, &page_info, &settings, &handle);
        assert_eq!(*handle.seen.lock().unwrap(), expected_invocations);
        assert!(
            output
                .body
                .contains(r#"<span><div class="page-rate-widget-box"></div></span>"#)
        );
        assert!(output.body.contains("No such module"));
        assert!(output.body.contains("<p>TODO: module Backlinks</p>"));
        assert!(!output.body.contains("TODO: module Redirect"));
        assert_eq!(
            output.styles,
            vec![
                ".rate{display:block}".to_owned(),
                ".rate{display:block}".to_owned(),
            ]
        );
        assert!(
            output
                .meta
                .iter()
                .any(|m| m.name == "rate" && m.value == "enabled")
        );
        assert_eq!(
            output.backlinks.internal_links,
            vec![
                PageRef::page_only("rate-target"),
                PageRef::page_only("exists"),
                PageRef::page_only("rate-target"),
            ]
        );
    }

    #[test]
    fn module_invocations_match_runtime_render_across_layouts_and_shapes() {
        use crate::data::UserInfo;
        use crate::render::{
            ModuleInvocationId, ModuleRenderContext, ModuleRenderOutcome, ModuleRenderer,
            PageExistenceResolver, ResourcePolicyResolver, UserInfoResolver,
        };
        use crate::tree::{
            AttributeMap, Bibliography, BibliographyList, Element, FootnoteRef, ListItem,
            ListType, Module,
        };
        use std::sync::Mutex;

        type Observed = (ModuleInvocationId, usize, &'static str, bool, bool);

        struct RecordingHandle {
            seen: Mutex<Vec<Observed>>,
        }

        impl PageExistenceResolver for RecordingHandle {
            fn page_exists(&self, _site: &str, _page: &str) -> bool {
                true
            }
        }

        impl UserInfoResolver for RecordingHandle {
            fn user_info(&self, _name: &str) -> Option<UserInfo<'static>> {
                None
            }
        }

        impl ResourcePolicyResolver for RecordingHandle {}

        impl ModuleRenderer for RecordingHandle {
            fn render_module(
                &self,
                module: &Module<'_>,
                ctx: &mut ModuleRenderContext<'_>,
            ) -> ModuleRenderOutcome {
                self.seen.lock().unwrap().push((
                    ctx.invocation_id(),
                    module as *const _ as usize,
                    module.name(),
                    ctx.inside_footnote(),
                    ctx.inside_bibliography(),
                ));
                ModuleRenderOutcome::Empty
            }
        }

        fn footnote_block(hide: bool) -> Element<'static> {
            Element::FootnoteBlock {
                title: None,
                hide,
                wikidot_wrappers: Box::new(Vec::new()),
                wikidot_inline_suffix: false,
                wikidot_inline_prefix: false,
                wikidot_tail_attached: false,
                wikidot_head_attached: false,
            }
        }

        fn frame_list() -> Element<'static> {
            Element::List {
                ltype: ListType::Bullet,
                items: Box::new(vec![ListItem::Elements {
                    elements: Box::new(vec![Element::WikidotBlockFrame(Box::new(
                        crate::tree::WikidotBlockFrameElement {
                            attributes: AttributeMap::new(),
                            children: vec![],
                            collapsible_link: None,
                            omit_close: false,
                            outer_close_eof: false,
                        },
                    ))]),
                    attributes: AttributeMap::new(),
                }]),
                attributes: AttributeMap::new(),
                wikidot_explicit_block: false,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: false,
            }
        }

        fn empty_list() -> Element<'static> {
            Element::List {
                ltype: ListType::Bullet,
                items: Box::new(vec![]),
                attributes: AttributeMap::new(),
                wikidot_explicit_block: false,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: false,
            }
        }

        let page_info = PageInfo::dummy();
        let mut cases: Vec<(&str, Layout, SyntaxTree<'static>)> = Vec::new();

        cases.push((
            "explicit-footnote-block",
            Layout::Wikidot,
            SyntaxTree {
                elements: vec![
                    footnote_block(false),
                    Element::Module(Box::new(Module::Categories {
                        include_hidden: false,
                    })),
                ],
                footnotes: vec![vec![Element::Module(Box::new(Module::rate()))]],
                ..SyntaxTree::default()
            },
        ));
        cases.push((
            "auto-footnote-block",
            Layout::Wikidot,
            SyntaxTree {
                elements: vec![Element::Text(cow!("lead"))],
                footnotes: vec![vec![Element::Module(Box::new(Module::rate()))]],
                needs_footnote_block: true,
                ..SyntaxTree::default()
            },
        ));
        cases.push((
            "two-explicit-footnote-blocks",
            Layout::Wikidot,
            SyntaxTree {
                elements: vec![footnote_block(false), footnote_block(false)],
                footnotes: vec![
                    vec![Element::Module(Box::new(Module::rate()))],
                    vec![Element::Module(Box::new(Module::Backlinks { page: None }))],
                ],
                ..SyntaxTree::default()
            },
        ));
        cases.push((
            "tiered-two-footnotes-after-footnotes-box",
            Layout::Wikidot,
            SyntaxTree {
                elements: vec![footnote_block(false)],
                footnotes: vec![
                    vec![
                        Element::Text(cow!("lead")),
                        frame_list(),
                        Element::Text(cow!("between")),
                        empty_list(),
                        Element::Text(cow!("outer-1")),
                        empty_list(),
                        Element::Module(Box::new(Module::rate())),
                    ],
                    vec![
                        Element::Module(Box::new(Module::Backlinks { page: None })),
                        empty_list(),
                        Element::Module(Box::new(Module::Categories {
                            include_hidden: false,
                        })),
                    ],
                ],
                ..SyntaxTree::default()
            },
        ));
        let mut legacy_bib = Bibliography::new();
        legacy_bib.add(
            cow!("ref0"),
            vec![Element::Module(Box::new(Module::rate()))],
        );
        let _ = legacy_bib.add_nested(cow!("nested"));
        let mut legacy_bibs = BibliographyList::new();
        legacy_bibs.push(legacy_bib);
        cases.push((
            "legacy-direct-bibliography",
            Layout::Wikidot,
            SyntaxTree {
                elements: vec![
                    Element::BibliographyBlock {
                        index: 0,
                        title: None,
                        hide: false,
                    },
                    Element::Module(Box::new(Module::Backlinks { page: None })),
                ],
                bibliographies: legacy_bibs,
                ..SyntaxTree::default()
            },
        ));
        let mut nonlegacy_bib = Bibliography::new();
        nonlegacy_bib.add(
            cow!("ref0"),
            vec![Element::Module(Box::new(Module::rate()))],
        );
        let _ = nonlegacy_bib.add_nested(cow!("nested"));
        let mut nonlegacy_bibs = BibliographyList::new();
        nonlegacy_bibs.push(nonlegacy_bib);
        cases.push((
            "nonlegacy-direct-bibliography-and-hidden-block",
            Layout::Wikijump,
            SyntaxTree {
                elements: vec![
                    Element::BibliographyBlock {
                        index: 0,
                        title: None,
                        hide: true,
                    },
                    Element::BibliographyBlock {
                        index: 0,
                        title: None,
                        hide: false,
                    },
                    Element::BibliographyCite {
                        label: Box::new(cow!("ref0")),
                        brackets: false,
                        inline: true,
                    },
                ],
                bibliographies: nonlegacy_bibs,
                ..SyntaxTree::default()
            },
        ));
        cases.push((
            "nonlegacy-hidden-footnote-block-and-inline-cite",
            Layout::Wikijump,
            SyntaxTree {
                elements: vec![
                    footnote_block(true),
                    Element::Footnote(FootnoteRef::new(0)),
                    Element::Link {
                        ltype: crate::tree::LinkType::Page,
                        link: Box::new(crate::tree::LinkLocation::Page(
                            crate::data::PageRef::page_only("exists"),
                        )),
                        label: Box::new(crate::tree::LinkLabel::Title(cow!("exists"))),
                        target: None,
                    },
                    Element::User {
                        name: Box::new(cow!("nobody")),
                        show_avatar: false,
                    },
                    Element::Footnote(FootnoteRef::new(1)),
                ],
                footnotes: vec![vec![Element::Module(Box::new(Module::rate()))]],
                ..SyntaxTree::default()
            },
        ));
        cases.push((
            "nonlegacy-visible-footnote-block",
            Layout::Wikijump,
            SyntaxTree {
                elements: vec![footnote_block(false)],
                footnotes: vec![vec![Element::Module(Box::new(Module::rate()))]],
                ..SyntaxTree::default()
            },
        ));
        cases.push((
            "nonlegacy-hidden-footnote-block-before-visible-module",
            Layout::Wikijump,
            SyntaxTree {
                elements: vec![
                    footnote_block(true),
                    Element::Module(Box::new(Module::rate())),
                ],
                footnotes: vec![vec![Element::Module(Box::new(Module::Categories {
                    include_hidden: false,
                }))]],
                ..SyntaxTree::default()
            },
        ));

        for (name, layout, tree) in cases {
            let expected: Vec<Observed> = tree
                .module_invocations(layout)
                .into_iter()
                .map(|item| {
                    (
                        item.id,
                        item.module as *const _ as usize,
                        item.module.name(),
                        item.inside_footnote,
                        item.inside_bibliography,
                    )
                })
                .collect();
            let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
            let handle = RecordingHandle {
                seen: Mutex::new(Vec::new()),
            };
            let _ = HtmlRender.render_with_handle(&tree, &page_info, &settings, &handle);
            assert_eq!(*handle.seen.lock().unwrap(), expected, "shape {name}");
        }
    }
}
