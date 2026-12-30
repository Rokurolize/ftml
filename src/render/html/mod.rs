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
mod buffer;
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
    render_elements, render_elements_releasing,
};
use crate::data::PageInfo;
use crate::render::{Handle, PageExistenceResolver, Render, UserInfoResolver};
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

    /// Renders HTML while consuming the syntax tree.
    ///
    /// This produces the same output as [`Self::render`], but releases each
    /// root element's storage after that element has been rendered. Prefer it
    /// when the caller does not need the tree afterward.
    pub fn render_owned(
        &self,
        tree: SyntaxTree<'_>,
        page_info: &PageInfo,
        settings: &WikitextSettings,
    ) -> HtmlOutput {
        self.render_owned_with_resolvers_and_code_link_allowlist(
            tree, page_info, settings, &Handle, &Handle, None,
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
        if tree_requires_bounded_tree_stack(tree) {
            run_on_bounded_tree_stack("ftml-html-render", || {
                self.render_with_resolvers_on_current_stack(
                    tree,
                    page_info,
                    settings,
                    page_existence,
                    user_info,
                    allowed_code_link_names,
                )
            })
        } else {
            self.render_with_resolvers_on_current_stack(
                tree,
                page_info,
                settings,
                page_existence,
                user_info,
                allowed_code_link_names,
            )
        }
    }

    /// Renders HTML with caller-supplied resolvers while consuming the tree.
    ///
    /// This produces the same output as
    /// [`Self::render_with_resolvers`], but releases root element storage as
    /// rendering progresses.
    pub fn render_owned_with_resolvers(
        &self,
        tree: SyntaxTree<'_>,
        page_info: &PageInfo,
        settings: &WikitextSettings,
        page_existence: &dyn PageExistenceResolver,
        user_info: &dyn UserInfoResolver,
    ) -> HtmlOutput {
        self.render_owned_with_resolvers_and_code_link_allowlist(
            tree,
            page_info,
            settings,
            page_existence,
            user_info,
            None,
        )
    }

    /// Renders HTML with caller-supplied resolvers and a code-link allowlist
    /// while consuming the tree.
    ///
    /// The allowlist contract is the same as
    /// [`Self::render_with_resolvers_and_code_link_allowlist`].
    pub fn render_owned_with_resolvers_and_code_link_allowlist(
        &self,
        tree: SyntaxTree<'_>,
        page_info: &PageInfo,
        settings: &WikitextSettings,
        page_existence: &dyn PageExistenceResolver,
        user_info: &dyn UserInfoResolver,
        allowed_code_link_names: Option<&HashSet<String>>,
    ) -> HtmlOutput {
        if tree_requires_bounded_tree_stack(&tree) {
            run_on_bounded_tree_stack("ftml-html-render", || {
                self.render_owned_with_resolvers_on_current_stack(
                    tree,
                    page_info,
                    settings,
                    page_existence,
                    user_info,
                    allowed_code_link_names,
                )
            })
        } else {
            self.render_owned_with_resolvers_on_current_stack(
                tree,
                page_info,
                settings,
                page_existence,
                user_info,
                allowed_code_link_names,
            )
        }
    }

    fn render_with_resolvers_on_current_stack(
        &self,
        tree: &SyntaxTree,
        page_info: &PageInfo,
        settings: &WikitextSettings,
        page_existence: &dyn PageExistenceResolver,
        user_info: &dyn UserInfoResolver,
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

        let mut ctx = HtmlContext::with_resolvers_and_code_link_allowlist(
            page_info,
            (page_existence, user_info),
            settings,
            &tree.table_of_contents,
            &tree.footnotes,
            &tree.bibliographies,
            &tree.code_blocks,
            tree.wikitext_len,
            allowed_code_link_names,
        );

        if settings.layout.legacy() {
            preregister_wikidot_equations(
                &mut ctx,
                &tree.elements,
                &tree.bibliographies,
                tree.needs_footnote_block,
            );
            preregister_wikidot_tabview_navs(
                &mut ctx,
                &tree.elements,
                &tree.bibliographies,
            );
        }
        render_contents(&mut ctx, tree);
        ctx.into()
    }

    fn render_owned_with_resolvers_on_current_stack(
        &self,
        tree: SyntaxTree<'_>,
        page_info: &PageInfo,
        settings: &WikitextSettings,
        page_existence: &dyn PageExistenceResolver,
        user_info: &dyn UserInfoResolver,
        allowed_code_link_names: Option<&HashSet<String>>,
    ) -> HtmlOutput {
        debug!(
            "Rendering HTML with tree ownership (site {}, page {}, category {})",
            page_info.site.as_ref(),
            page_info.page.as_ref(),
            match &page_info.category {
                Some(category) => category.as_ref(),
                None => "_default",
            },
        );

        let SyntaxTree {
            mut elements,
            table_of_contents,
            html_blocks,
            code_blocks,
            footnotes,
            needs_footnote_block,
            bibliographies,
            wikitext_len,
        } = tree;
        drop(html_blocks);

        let mut ctx = HtmlContext::with_resolvers_and_code_link_allowlist(
            page_info,
            (page_existence, user_info),
            settings,
            &table_of_contents,
            &footnotes,
            &bibliographies,
            &code_blocks,
            wikitext_len,
            allowed_code_link_names,
        );

        if settings.layout.legacy() {
            preregister_wikidot_equations(
                &mut ctx,
                &elements,
                &bibliographies,
                needs_footnote_block,
            );
            preregister_wikidot_tabview_navs(&mut ctx, &elements, &bibliographies);
        }
        render_contents_releasing(&mut ctx, &mut elements, needs_footnote_block);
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
        self.render_with_page_existence(tree, page_info, settings, &Handle)
    }
}

fn render_contents_releasing(
    ctx: &mut HtmlContext,
    elements: &mut Vec<Element<'_>>,
    needs_footnote_block: bool,
) {
    render_elements_releasing(ctx, elements);

    if needs_footnote_block {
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
            },
        );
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

    fn assert_owned_render_matches_borrowed(
        tree: SyntaxTree<'_>,
        settings: &WikitextSettings,
    ) {
        let page_info = PageInfo::dummy();
        let borrowed = HtmlRender.render(&tree, &page_info, settings);
        let owned = HtmlRender.render_owned(tree, &page_info, settings);

        assert_eq!(owned.body, borrowed.body, "rendered bodies differ");
        assert_eq!(owned.styles, borrowed.styles, "rendered styles differ");
        let owned_meta = owned
            .meta
            .iter()
            .map(|meta| (meta.tag_type, meta.name.as_str(), meta.value.as_str()))
            .collect::<Vec<_>>();
        let borrowed_meta = borrowed
            .meta
            .iter()
            .map(|meta| (meta.tag_type, meta.name.as_str(), meta.value.as_str()))
            .collect::<Vec<_>>();
        assert_eq!(owned_meta, borrowed_meta, "rendered metadata differ");
        assert_eq!(
            owned.resource_requirements, borrowed.resource_requirements,
            "rendered resource requirements differ",
        );
    }

    #[test]
    fn owned_render_matches_borrowed_render_for_sibling_dependent_roots() {
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let tree = SyntaxTree {
            elements: vec![
                Element::Text(cow!("alpha")),
                Element::Text(cow!("beta")),
                Element::LineBreak,
                Element::Text(cow!(" gamma")),
                Element::HorizontalRule,
                Element::HorizontalRule,
                Element::Style(cow!(".owned { color: red; }")),
                Element::Text(cow!("omega")),
            ],
            ..SyntaxTree::default()
        };
        assert_owned_render_matches_borrowed(tree, &settings);
    }

    #[test]
    fn owned_render_matches_borrowed_render_for_mixed_wikidot_documents() {
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let page_info = PageInfo::dummy();
        for input in [
            "----\n----",
            "[[math]]x[[/math]]\n[[math]]y[[/math]]",
            "[[toc]]\n+ one\n\nbody",
            "[[collapsible]]x[[/collapsible]]\ntail",
            "||a||\ntail",
            "[[footnote]]note[[/footnote]]\n\nbody",
            "[[bibliography]]\n: a : alpha\n[[/bibliography]]\n\n[[bibcite a]]",
        ] {
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, settings.layout);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            assert_owned_render_matches_borrowed(tree, &settings);
        }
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
}
