/*
 * render/html/element/module.rs
 *
 * ftml - Library to parse Wikidot text
 * Copyright (C) 2019-2026 Wikijump Team
 *
 * This program is free software: you can redistribute it and/or modify
 * it under the terms of the GNU Affero General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 */

use super::prelude::*;
use crate::render::{HostFragmentOutcome, ModuleRenderOutcome};
use crate::tree::Module;

pub fn render_module(ctx: &mut HtmlContext, module: &Module<'_>) {
    if let Module::HostFragment(fragment) = module {
        let outcome = ctx.with_module_render_context(module, |handle, module_ctx| {
            handle.render_host_fragment(fragment, module_ctx)
        });
        match outcome {
            HostFragmentOutcome::Html(html) => {
                ctx.push_raw_str(&html);
                render_elements(ctx, &fragment.children);
            }
            HostFragmentOutcome::Wrap { open, close } => {
                ctx.push_raw_str(&open);
                render_elements(ctx, &fragment.children);
                ctx.push_raw_str(&close);
            }
            HostFragmentOutcome::Empty => render_elements(ctx, &fragment.children),
            HostFragmentOutcome::Unhandled => {
                ctx.push_escaped_text(&fragment.source);
                if fragment.children.is_empty()
                    && let Some(body) = &fragment.body
                {
                    ctx.push_escaped_text(body);
                }
                render_elements(ctx, &fragment.children);
                if let Some(closing_source) = &fragment.closing_source {
                    ctx.push_escaped_text(closing_source);
                }
            }
        }
        return;
    }

    let outcome = ctx.with_module_render_context(module, |handle, module_ctx| {
        handle.render_module(module, module_ctx)
    });
    match outcome {
        ModuleRenderOutcome::Html(html) => ctx.push_raw_str(&html),
        ModuleRenderOutcome::Empty => {}
        ModuleRenderOutcome::Unhandled => match module {
            Module::Css {
                arguments, body, ..
            } => {
                super::render_style(ctx, body);
                if ctx.layout().legacy()
                    && arguments.iter().any(|argument| {
                        argument.name.eq_ignore_ascii_case("show")
                            && argument.value.trim().eq_ignore_ascii_case("true")
                    })
                {
                    super::render_code(
                        ctx,
                        &crate::tree::CodeBlock {
                            contents: body.clone(),
                            language: Some("css".into()),
                            ..crate::tree::CodeBlock::default()
                        },
                    );
                }
            }
            Module::Runtime { name, .. }
                if ctx.layout() == Layout::Wikidot
                    && !Module::is_wikidot_standard_runtime_name(name) =>
            {
                ctx.html()
                    .div()
                    .attr(attr!("class" => "error-block"))
                    .inner(|ctx| {
                        ctx.push_escaped_text("[[module ");
                        ctx.html().em().contents(name);
                        ctx.push_escaped_text("]] No such module, please ");
                        ctx.html()
                            .a()
                            .attr(attr!(
                                "href" => "https://www.wikidot.com/doc:modules",
                                "target" => "_blank",
                            ))
                            .contents("check available modules");
                        ctx.push_escaped_text(" and fix this page.");
                    });
            }
            _ => ctx.handle().render_module(ctx.buffer(), module),
        },
    }
}

#[cfg(test)]
mod host_fragment_tests {
    use super::*;
    use crate::data::{PageInfo, UserInfo};
    use crate::layout::Layout;
    use crate::render::{
        HostFragmentOutcome, ModuleInvocationId, ModuleRenderContext,
        ModuleRenderOutcome, ModuleRenderer, PageExistenceResolver,
        ResourcePolicyResolver, UserInfoResolver,
    };
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        Container, ContainerType, HostFragment, HostFragmentPlacement, SyntaxTree,
    };
    use std::sync::Mutex;

    #[derive(Debug, Default)]
    struct Fragments {
        seen: Mutex<Vec<(usize, String, HostFragmentPlacement)>>,
    }

    impl PageExistenceResolver for Fragments {
        fn page_exists(&self, _site: &str, _page: &str) -> bool {
            false
        }
    }

    impl UserInfoResolver for Fragments {
        fn user_info(&self, _name: &str) -> Option<UserInfo<'static>> {
            None
        }
    }

    impl ModuleRenderer for Fragments {
        fn render_module(
            &self,
            _module: &Module<'_>,
            _ctx: &mut ModuleRenderContext<'_>,
        ) -> ModuleRenderOutcome {
            ModuleRenderOutcome::Unhandled
        }

        fn render_host_fragment(
            &self,
            fragment: &HostFragment<'_>,
            ctx: &mut ModuleRenderContext<'_>,
        ) -> HostFragmentOutcome {
            let id = ctx.invocation_id().0;
            self.seen.lock().unwrap().push((
                id,
                fragment.name.to_string(),
                fragment.placement,
            ));
            ctx.push_style(format!(".host-{}-{id}{{color:red}}", fragment.name));

            match fragment.name.as_ref() {
                "inline" => HostFragmentOutcome::Html(
                    "<span class=\"host-inline\">inline</span>".to_owned(),
                ),
                "wrapper" => HostFragmentOutcome::Wrap {
                    open: "<figure class=\"host-figure\">".to_owned(),
                    close: "</figure>".to_owned(),
                },
                "child" => HostFragmentOutcome::Html("<small>child</small>".to_owned()),
                "empty" => HostFragmentOutcome::Empty,
                "empty-wrapper" => HostFragmentOutcome::Empty,
                "duplicate" if id == 8 => {
                    HostFragmentOutcome::Html("<b>first occurrence</b>".to_owned())
                }
                "duplicate" => HostFragmentOutcome::Empty,
                _ => HostFragmentOutcome::Unhandled,
            }
        }
    }

    impl ResourcePolicyResolver for Fragments {}

    #[test]
    fn host_fragments_render_at_typed_positions_with_ordered_effects() {
        let page = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let handle = Fragments::default();
        let tree = SyntaxTree {
            elements: vec![
                Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    vec![
                        Element::Text("前".into()),
                        HostFragment::inline("inline", "[[collapse-all]]").into_element(),
                        Element::Text("後".into()),
                    ],
                    Default::default(),
                ))),
                HostFragment::block("wrapper", "[[figure class='wide']]")
                    .with_argument("class", "wide")
                    .with_body("body")
                    .with_closing_source("[[/figure]]")
                    .with_children(vec![
                        Element::Text("inside:".into()),
                        HostFragment::inline("child", "[[footnote 1]]").into_element(),
                    ])
                    .into_element(),
                HostFragment::block("empty-wrapper", "[[empty-wrapper]]")
                    .with_children(vec![Element::Text("empty child".into())])
                    .into_element(),
                HostFragment::block("unhandled-wrapper", "[[unhandled-wrapper]]")
                    .with_body("ignored body")
                    .with_closing_source("[[/unhandled-wrapper]]")
                    .with_children(vec![Element::Text("unhandled child".into())])
                    .into_element(),
                HostFragment::inline("missing", "[[widget value='<bad>']]")
                    .with_body("<body>")
                    .with_closing_source("[[/widget]]")
                    .into_element(),
                HostFragment::inline("missing-no-body", "[[missing-no-body]]")
                    .into_element(),
                HostFragment::inline("empty", "[[empty]]").into_element(),
                HostFragment::inline("duplicate", "first").into_element(),
                HostFragment::inline("duplicate", "second").into_element(),
                Element::Module(Box::new(Module::Runtime {
                    name: "ordinary".into(),
                    arguments: Vec::new(),
                    body: "".into(),
                })),
                Element::Link {
                    ltype: crate::tree::LinkType::Page,
                    link: Box::new(crate::tree::LinkLocation::Page(
                        crate::data::PageRef::page_only("missing"),
                    )),
                    label: Box::new(crate::tree::LinkLabel::Title("missing".into())),
                    target: None,
                },
                Element::User {
                    name: Box::new("missing-user".into()),
                    show_avatar: false,
                },
            ],
            ..SyntaxTree::default()
        };

        let planned = tree.module_invocations(Layout::Wikijump);
        assert_eq!(
            planned.iter().map(|entry| entry.id).collect::<Vec<_>>(),
            (0..11).map(ModuleInvocationId).collect::<Vec<_>>(),
        );
        assert!(
            planned[..10]
                .iter()
                .all(|entry| matches!(entry.module, Module::HostFragment(_)))
        );
        assert!(matches!(planned[10].module, Module::Runtime { .. }));

        let output = crate::render::html::HtmlRender
            .render_with_handle(&tree, &page, &settings, &handle);

        assert!(
            output
                .body
                .contains("<p>前<span class=\"host-inline\">inline</span>後</p>")
        );
        assert!(output.body.contains(
            "<figure class=\"host-figure\">inside:<small>child</small></figure>"
        ));
        assert!(output.body.contains("empty child"));
        assert!(
            output
                .body
                .contains("[[unhandled-wrapper]]unhandled child[[/unhandled-wrapper]]")
        );
        assert!(
            output.body.contains(
                "[[widget value=&#39;&lt;bad&gt;&#39;]]&lt;body&gt;[[/widget]]"
            ),
            "{}",
            output.body
        );
        assert!(output.body.contains("[[missing-no-body]]"));
        assert!(!output.body.contains("[[empty]]"));
        assert_eq!(output.body.matches("first occurrence").count(), 1);
        assert_eq!(output.styles.len(), 10);
        assert_eq!(output.styles[0], ".host-inline-0{color:red}");
        assert_eq!(output.styles[1], ".host-wrapper-1{color:red}");
        assert_eq!(output.styles[2], ".host-child-2{color:red}");
        assert_eq!(output.styles[8], ".host-duplicate-8{color:red}");
        assert_eq!(output.styles[9], ".host-duplicate-9{color:red}");
        assert_eq!(
            *handle.seen.lock().unwrap(),
            vec![
                (0, "inline".to_owned(), HostFragmentPlacement::Inline),
                (1, "wrapper".to_owned(), HostFragmentPlacement::Block),
                (2, "child".to_owned(), HostFragmentPlacement::Inline),
                (3, "empty-wrapper".to_owned(), HostFragmentPlacement::Block),
                (
                    4,
                    "unhandled-wrapper".to_owned(),
                    HostFragmentPlacement::Block
                ),
                (5, "missing".to_owned(), HostFragmentPlacement::Inline),
                (
                    6,
                    "missing-no-body".to_owned(),
                    HostFragmentPlacement::Inline
                ),
                (7, "empty".to_owned(), HostFragmentPlacement::Inline),
                (8, "duplicate".to_owned(), HostFragmentPlacement::Inline),
                (9, "duplicate".to_owned(), HostFragmentPlacement::Inline),
            ],
        );
    }

    #[test]
    fn raw_module_syntax_cannot_create_a_typed_host_fragment() {
        let page = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source =
            "[[module HostFragment name=\"inline\"]]\nuser body\n[[/module]]".to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokenization, &page, &settings).into();
        let handle = Fragments::default();

        assert!(!tree.module_invocations(Layout::Wikidot).is_empty());
        assert!(
            tree.module_invocations(Layout::Wikidot)
                .iter()
                .all(|invocation| !matches!(invocation.module, Module::HostFragment(_)))
        );
        let output = crate::render::html::HtmlRender
            .render_with_handle(&tree, &page, &settings, &handle);
        assert!(!output.body.contains("host-inline"));
        assert!(output.body.contains("HostFragment"));
        assert!(handle.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn default_host_fragment_hook_keeps_missing_body_literal() {
        let page = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let tree = SyntaxTree {
            elements: vec![
                HostFragment::block("missing", "[[missing]]")
                    .with_body("<body>")
                    .with_closing_source("[[/missing]]")
                    .into_element(),
            ],
            ..SyntaxTree::default()
        };

        let output = crate::render::html::HtmlRender.render_with_handle(
            &tree,
            &page,
            &settings,
            &crate::render::SHARED_HANDLE,
        );

        assert_eq!(output.body, "[[missing]]&lt;body&gt;[[/missing]]");
    }
}
