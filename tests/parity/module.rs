use ftml::data::PageInfo;
use ftml::layout::Layout;
use ftml::parsing::ParseErrorKind;
use ftml::render::{Render, html::HtmlRender};
use ftml::settings::{WikitextMode, WikitextSettings};
use ftml::tree::{Element, Module};

#[test]
fn quoted_module_markers_remain_literal_like_wikidot() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    for input in [
        "> [[module CSS]]\n> .OMEGA_CSS_DEPTH_ONE { color: red; }\n> [[/module]]",
        ">> [[module CSS]]\n>> .OMEGA_CSS_DEPTH_TWO { color: red; }\n>> [[/module]]",
        "> > [[module CSS]]\n> > .OMEGA_CSS_SPACED_INNER { color: red; }\n> > [[/module]]",
        ">> [[module CSS]]\n>> .OMEGA_CSS_SHALLOW_CLOSE { color: red; }\n> [[/module]]\n> OMEGA_AFTER_SHALLOW",
        "> [[module CSS]]\n> .OMEGA_CSS_DEEP_CLOSE { color: red; }\n>> [[/module]]\n> OMEGA_AFTER_DEEP",
        "> [[module CSS]]\n> .OMEGA_CSS_UNCLOSED { color: red; }\n> OMEGA_QUOTED_AFTER_UNCLOSED\nOMEGA_OUTSIDE_AFTER_UNCLOSED",
        "> [[module Rate show=\"OMEGA_RATE_DEPTH_ONE\"]]",
        ">> [[module Rate show=\"OMEGA_RATE_DEPTH_TWO\"]]",
        "> [[module CountPages category=\"OMEGA_COUNT_DEPTH_ONE\"]]",
    ] {
        let tokenization = ftml::tokenize(input);
        let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();

        let debug = format!("{tree:?}");
        assert!(!debug.contains("Style("), "{input:?}: {debug}");
        assert!(!debug.contains("Module("), "{input:?}: {debug}");
        assert!(debug.contains("Text(\"module\")"), "{input:?}: {debug}");
    }
}

#[test]
fn wikidot_leading_space_module_openers_remain_literal() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    for input in [
        "[[ module BACKlinks ]]",
        "[[ module Rate ]]",
        "[[ module Categories ]]",
        "[[ module Join ]]",
        "[[ module PageTree ]]",
        "[[ module CSS ]]",
    ] {
        let tokenization = ftml::tokenize(input);
        let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();

        let debug = format!("{tree:?}");
        assert!(!debug.contains("Module("), "{input:?}: {debug}");
        assert!(debug.contains("Text(\"module\")"), "{input:?}: {debug}");
    }
}

#[test]
fn wikijump_layout_keeps_leading_space_module_extension() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let tokenization = ftml::tokenize("[[ module Rate ]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        tree.elements.iter().any(|element| matches!(
            element,
            Element::Module(module) if matches!(module.as_ref(), Module::Rate { .. })
        )),
        "{tree:?}"
    );
}

#[test]
fn wikidot_module_closer_inside_inline_markup_stays_literal() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let input = concat!(
        "[[module Rate]]\n",
        "line-one\n",
        "**##var(--c-keyword)|[[/module]]##**\n",
        "line-two\n",
    );
    let tokenization = ftml::tokenize(input);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(html.contains("TODO: module Rate"), "{html}");
    assert!(html.contains("line-one"), "{html}");
    assert!(html.contains("line-two"), "{html}");
    assert!(html.contains("[[/module]]"), "{html}");
}

#[test]
fn wikidot_unknown_module_renders_the_live_error_block() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = ftml::tokenize("[[module NoSuchModuleWithThisName]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        HtmlRender.render(&tree, &page_info, &settings).body,
        concat!(
            r#"<div class="error-block">[[module <em>NoSuchModuleWithThisName</em>]] No such module, please "#,
            r#"<a href="https://www.wikidot.com/doc:modules" target="_blank">check available modules</a>"#,
            " and fix this page.</div>",
        ),
    );
}

#[test]
fn wikidot_empty_unknown_module_body_is_a_runtime_element() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = String::from("[[module Nosuch]]\n[[/module]]");
    ftml::preprocess_for_layout(&mut source, Layout::Wikidot);
    let tokenization = ftml::tokenize(&source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(
        errors
            .iter()
            .all(|error| error.kind() == ParseErrorKind::NoRulesMatch),
        "{errors:#?}",
    );
    assert!(
        matches!(
            &tree.elements[0],
            Element::Module(module)
                if matches!(module.as_ref(), Module::Runtime { name, body, .. } if name == "Nosuch" && body.is_empty())
        ),
        "{tree:#?}",
    );
    assert!(
        HtmlRender
            .render(&tree, &page_info, &settings)
            .body
            .ends_with("<p>[[/module]]</p>"),
        "{tree:#?}",
    );
}

#[test]
fn wikidot_unknown_inline_body_remains_literal() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization =
        ftml::tokenize("[[module UnknownOracleModule]]preserved body[[/module]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(
        errors.iter().any(|error| matches!(
            error.kind(),
            ParseErrorKind::RuleFailed | ParseErrorKind::BlockMissingCloseBrackets
        )),
        "{errors:#?}",
    );
    assert_eq!(
        HtmlRender.render(&tree, &page_info, &settings).body,
        "<p>[[module UnknownOracleModule]]preserved body[[/module]]</p>",
    );
}

#[test]
fn wikidot_unknown_module_boundary_matches_live_source_shapes() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    for (input, literal) in [
        ("[[module UnknownOracleModule]]TAIL", true),
        ("[[module UnknownOracleModule]][[/module]]", true),
        ("[[module UnknownOracleModule]]\nbody\n[[/module]]", false),
        ("[[module UnknownOracleModule foo=\"bar\"]]", false),
    ] {
        let tokenization = ftml::tokenize(input);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

        let body = HtmlRender.render(&tree, &page_info, &settings).body;
        if literal {
            assert_eq!(body, format!("<p>{input}</p>"), "{input:?}");
            assert!(
                errors
                    .iter()
                    .any(|error| error.kind() == ParseErrorKind::RuleFailed),
                "{input:?}: {errors:#?}",
            );
        } else {
            assert!(errors.is_empty(), "{input:?}: {errors:#?}");
            assert!(
                body.starts_with(r#"<div class="error-block">[[module <em>UnknownOracleModule</em>]] No such module"#),
                "{input:?}: {body}",
            );
        }
    }
}

#[test]
fn wikidot_runtime_module_does_not_consume_a_nested_module_closer() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = String::from(concat!(
        "[[module Members]]\n",
        "INTERVENING\n",
        "[[div class=\"licensebox\"]]\n",
        "[[collapsible show=\"open\" hide=\"close\"]]\n",
        "COLLAPSIBLE\n",
        "[[module ListPages range=\".\"]]\n",
        "LISTBODY\n",
        "[[/module]]\n",
        "AFTER\n",
        "[[/collapsible]]\n",
        "[[/div]]\n",
        "TAIL\n",
    ));
    ftml::preprocess_for_layout(&mut source, Layout::Wikidot);
    let tokenization = ftml::tokenize(&source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let output = HtmlRender.render(&tree, &page_info, &settings);

    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        matches!(
            &tree.elements[0],
            Element::Module(module)
                if matches!(module.as_ref(), Module::Runtime { name, body, .. } if name == "Members" && body.is_empty())
        ),
        "{tree:#?}",
    );
    assert!(
        output.body.contains("TODO: module ListPages"),
        "{}",
        output.body
    );
    assert!(output.body.contains("INTERVENING"));
    assert!(output.body.contains("AFTER"));
    assert!(output.body.contains("TAIL"));
}

#[test]
fn wikidot_unknown_module_body_ownership_matches_live_boundaries() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let inline_tail =
        ftml::tokenize("[[module UnknownOracleModule]]TAIL\n[[module RandomPage]]");
    let (tree, errors) = ftml::parse(&inline_tail, &page_info, &settings).into();
    assert!(
        errors
            .iter()
            .any(|error| error.kind() == ParseErrorKind::RuleFailed),
        "{errors:#?}",
    );
    assert!(
        HtmlRender
            .render(&tree, &page_info, &settings)
            .body
            .contains("[[module UnknownOracleModule]]TAIL</p>")
    );
    assert!(
        HtmlRender
            .render(&tree, &page_info, &settings)
            .body
            .contains("[[module <em>RandomPage</em>]] No such module")
    );

    let newline_unclosed =
        ftml::tokenize("[[module UnknownOracleModule]]\nbody\n[[module RandomPage]]");
    let (tree, errors) = ftml::parse(&newline_unclosed, &page_info, &settings).into();
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        HtmlRender.render(&tree, &page_info, &settings).body,
        concat!(
            r#"<div class="error-block">[[module <em>UnknownOracleModule</em>]] No such module, please "#,
            r#"<a href="https://www.wikidot.com/doc:modules" target="_blank">check available modules</a>"#,
            " and fix this page.</div>",
            "<p>body</p>\n",
            r#"<div class="error-block">[[module <em>RandomPage</em>]] No such module, please "#,
            r#"<a href="https://www.wikidot.com/doc:modules" target="_blank">check available modules</a>"#,
            " and fix this page.</div>",
        ),
    );
}

#[test]
fn wikidot_invalid_module_heads_remain_literal() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    for (input, expected_body) in [
        (
            r#"[[module foo="bar"]]"#,
            r#"<p>[[module foo=&quot;bar&quot;]]</p>"#,
        ),
        (
            "[[module https://example.com]]",
            r#"<p>[[module <a href="https://example.com">https://example.com</a>]]</p>"#,
        ),
    ] {
        let tokenization = ftml::tokenize(input);
        let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        assert_eq!(
            HtmlRender.render(&tree, &page_info, &settings).body,
            expected_body
        );
    }
}

#[test]
fn wikidot_module654_keeps_the_live_name_boundary() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let valid_unknown = ftml::tokenize("[[module654 UnknownOracleModule]]");
    let (tree, errors) = ftml::parse(&valid_unknown, &page_info, &settings).into();
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(HtmlRender.render(&tree, &page_info, &settings)
        .body
        .starts_with(
            r#"<div class="error-block">[[module <em>UnknownOracleModule</em>]] No such module"#,
        ));

    let invalid = ftml::tokenize("[[module654 class=\"\"]]\nv7 body\n[[/module654]]");
    let (tree, _errors) = ftml::parse(&invalid, &page_info, &settings).into();
    assert_eq!(
        HtmlRender.render(&tree, &page_info, &settings).body,
        "<p>[[module654 class=&quot;&quot;]]<br />\nv7 body<br />\n[[/module654]]</p>",
    );
}

#[test]
fn wikidot_module_alias_closers_do_not_cross() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    for opener in ["module", "module654"] {
        let source = format!(
            "Before\n[[{opener} CSS]]\n.parity-gap {{ color: red; }}\n[[/module654]]\nAfter\n",
        );
        let tokenization = ftml::tokenize(&source);
        let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        assert_eq!(
            HtmlRender.render(&tree, &page_info, &settings).body,
            concat!(
                "<p>Before</p>",
                "<p>.parity-gap { color: red; }<br />\n",
                "[[/module654]]<br />\n",
                "After</p>",
            ),
            "{opener}",
        );
    }
}

#[test]
fn module654_closer_policy_is_layout_specific() {
    let page_info = PageInfo::dummy();
    for (layout, closer) in [(Layout::Wikidot, "module"), (Layout::Wikijump, "module654")]
    {
        let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
        let source =
            format!("[[module654 CSS]]\n.parity-gap {{ color: blue; }}\n[[/{closer}]]",);
        let tokenization = ftml::tokenize(&source);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

        assert!(errors.is_empty(), "{layout:?}: {errors:#?}");
        assert!(
            tree.elements
                .iter()
                .any(|element| matches!(element, Element::Module(module) if matches!(module.as_ref(), Module::Css { .. }))),
            "{layout:?}: {tree:#?}",
        );
    }
}

#[test]
fn wikijump_unknown_module_remains_literal() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let tokenization = ftml::tokenize("[[module NoSuchModuleWithThisName]]");
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(!errors.is_empty());
    assert_eq!(
        HtmlRender.render(&tree, &page_info, &settings).body,
        "<p>[[module NoSuchModuleWithThisName]]</p>",
    );
}

#[test]
fn repeated_css_modules_do_not_multiply_hidden_range_work() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut source = String::new();
    for index in 0..600 {
        source.push_str(&format!(
            "[[module CSS]]\n.rm-{index} {{ color: red; }}\n[[/module]]\n",
        ));
    }

    ftml::reset_work();
    let tokenization = ftml::tokenize(&source);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        tree.elements
            .iter()
            .filter(|element| {
                matches!(element, Element::Module(module) if matches!(module.as_ref(), Module::Css { .. }))
            })
            .count(),
        600,
        "{tree:#?}",
    );
    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "work {} exceeded linear bound for {} input bytes",
        ftml::work_units(),
        ftml::input_bytes(),
    );
}

#[test]
fn wikidot_module_failure_fixture_recovers_without_changing_backlinks() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let input = concat!(
        "[[module NoSuchModuleWithThisName]]\n\n",
        "[[module backlinks invalid=\"argument\"]]\n\n",
        "[[module CSS]]",
    );
    let tokenization = ftml::tokenize(input);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(tree.elements.len(), 2);
    assert!(matches!(
        &tree.elements[1],
        Element::Module(module) if matches!(module.as_ref(), Module::Backlinks { page: None }),
    ));
}

#[test]
fn wikidot_multiline_unclosed_module_head_consumes_to_closer() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let input = "[[module ListPages category=\"a\"\n|| a || b ||\n[[/module]]";
    let tokenization = ftml::tokenize(input);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(html, "<p>TODO: module ListPages</p>");
}

#[test]
fn wikidot_standard_runtime_modules_are_recognized_without_error_block() {
    // Live-verified on sandbox-for-codex.wikidot.com:
    // ftml-m2-modules-20261208-105513-16386831 (rev 0, revision_id 1548877449).
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    for (input, expected_name, expected_body) in [
        (
            "[[module ListUsers users=\".\"]]\n%%title%%\n[[/module]]",
            "ListUsers",
            "%%title%%",
        ),
        (
            "[[module listusers users=\".\"]]\n%%title%%\n[[/module]]",
            "listusers",
            "%%title%%",
        ),
        (
            "[[module MailForm]]\n# name\n * title: Name\n[[/module]]",
            "MailForm",
            "# name\n * title: Name",
        ),
        ("[[module MailForm]]", "MailForm", ""),
        ("[[module ThemePreviewer]]", "ThemePreviewer", ""),
        ("[[module CountPages]]", "CountPages", ""),
        ("[[module Countpages]]", "Countpages", ""),
        (
            "[[module CountPages]]\n%%total%%\n[[/module]]",
            "CountPages",
            "%%total%%",
        ),
        ("[[module PageCalendar]]", "PageCalendar", ""),
        ("[[module Members]]", "Members", ""),
        ("[[module Comments]]", "Comments", ""),
        ("[[module NewPage]]", "NewPage", ""),
        ("[[module MembershipApply]]", "MembershipApply", ""),
        ("[[module SiteChanges]]", "SiteChanges", ""),
        (
            "[[module Feed src=\"https://example.com/rss.xml\"]]",
            "Feed",
            "",
        ),
    ] {
        let tokenization = ftml::tokenize(input);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{input:?}: {errors:#?}");
        assert!(
            matches!(
                tree.elements.as_slice(),
                [Element::Module(module)]
                    if matches!(module.as_ref(), Module::Runtime { name, body, .. } if name == expected_name && body == expected_body)
            ),
            "{input:?}: {tree:#?}",
        );

        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(!html.contains("No such module"), "{input:?}: {html}");
        assert_eq!(
            html,
            format!("<p>TODO: module {expected_name}</p>"),
            "{input:?}",
        );
    }
}

#[test]
fn wikidot_refcorr380_recognizes_runtime_modules_alongside_an_unknown_call() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let heads = [
        "Pages limit=\"0\"",
        "PagesByTag tag=\"dh26b7f9absent\"",
        "RatedPages category=\"dh26b7f9absent\"",
        "PreviousPage tags=\"+dh26b7f9absent\"",
        "NextPage tags=\"+dh26b7f9absent\"",
        "SearchUsers",
        "SearchAll",
        "SendInvitations",
        "AdSenseUnit",
        "MembershipByPassword",
        "Clone",
        "ForumMiniRecentThreads limit=\"2.5\"",
        "ForumMiniRecentPosts limit=\"2.5\"",
        "ForumMiniActiveThreads limit=\"2.5\"",
    ];
    let source = heads
        .iter()
        .map(|head| format!("[[module {head}]]\n\n"))
        .collect::<String>()
        + "[[module Dh26Nonexistent]]";
    let tokens = ftml::tokenize(&source);
    let (tree, _) = ftml::parse(&tokens, &page_info, &settings).into();
    let names: Vec<_> = tree
        .elements
        .iter()
        .filter_map(|element| match element {
            Element::Module(module) => match module.as_ref() {
                Module::Runtime { name, .. } => Some(name.as_ref()),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(
        names,
        heads.map(|head| head.split_ascii_whitespace().next().unwrap())
    );
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert_eq!(html.matches("No such module").count(), 1);
    assert!(html.contains("<em>Dh26Nonexistent</em>]] No such module"));
}

#[test]
fn wikidot_unknown_module_control_still_renders_no_such_module() {
    // Live-verified on sandbox-for-codex.wikidot.com:
    // ftml-m2-modules-20261208-105513-16386831 (rev 0, revision_id 1548877449).
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    let expected = concat!(
        r#"<div class="error-block">[[module <em>UnknownModuleControl</em>]] No such module, please "#,
        r#"<a href="https://www.wikidot.com/doc:modules" target="_blank">check available modules</a>"#,
        " and fix this page.</div>",
    );

    for input in [
        "[[module UnknownModuleControl]]",
        "[[module UnknownModuleControl]]\nbody text\n[[/module]]",
    ] {
        let tokenization = ftml::tokenize(input);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{input:?}: {errors:#?}");
        assert_eq!(
            HtmlRender.render(&tree, &page_info, &settings).body,
            expected,
            "{input:?}",
        );
    }
}

#[test]
fn wikidot_single_line_module_with_args_and_closer_invokes_module() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let input =
        "[[module ListPages category=\"_none_r5\" limit=\"1\"]]%%title%%[[/module]]";
    let tokenization = ftml::tokenize(input);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(html, "<p>TODO: module ListPages</p>");
    assert!(matches!(
        tree.elements.as_slice(),
        [Element::Module(module)] if matches!(module.as_ref(), Module::ListPages { body, .. } if body.is_empty()),
    ));

    for literal_input in [
        "[[module ListPages]]%%title%%[[/module]]",
        "[[module ListPages category=\"_none_r5\"]]%%title%%",
    ] {
        let tok = ftml::tokenize(literal_input);
        let (lit_tree, lit_errors) = ftml::parse(&tok, &page_info, &settings).into();
        assert!(
            lit_errors.iter().any(|error| matches!(
                error.kind(),
                ParseErrorKind::RuleFailed | ParseErrorKind::BlockMissingCloseBrackets
            )),
            "{literal_input:?}: {lit_errors:#?}",
        );
        assert!(
            !HtmlRender
                .render(&lit_tree, &page_info, &settings)
                .body
                .contains("TODO: module"),
            "{literal_input:?}",
        );
    }
}

#[test]
fn wikidot_module_opener_ignores_inner_closing_brackets_before_line_end() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    for input in [
        "[[module ListPages prependLine=\"|| a ||\"]]\"]]\n|| b ||\n[[/module]]",
        "[[module ListPages prependLine=\"[[[a]]]\"]]\n|| b ||\n[[/module]]",
    ] {
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokenization = ftml::tokenize(&source);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;

        assert!(errors.is_empty(), "{input:?}: {errors:#?}");
        assert_eq!(html, "<p>TODO: module ListPages</p>", "{input:?}");
        assert!(
            matches!(
                tree.elements.as_slice(),
                [Element::Module(module)] if matches!(module.as_ref(), Module::ListPages { body, .. } if body == "|| b ||")
            ),
            "{input:?}: {tree:#?}",
        );
    }

    let mut trailing = "[[module ListPages a=\"1\"]] trailing\nhello".to_owned();
    ftml::preprocess_for_layout(&mut trailing, Layout::Wikidot);
    let tokenization = ftml::tokenize(&trailing);
    let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    assert!(!html.contains("TODO: module ListPages"), "{html}");
    assert!(html.contains("trailing"), "{html}");
}

#[test]
fn wikidot_module_body_preserves_trailing_backslash_continuations() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    let mut list_pages = concat!(
        "[[module ListPages]]\n",
        "[[ul]][[li]]\\\n",
        "hello\\\n",
        "[[/li]][[/ul]]\\\n",
        "[[/module]]",
    )
    .to_owned();
    ftml::preprocess_for_layout(&mut list_pages, Layout::Wikidot);
    let tokenization = ftml::tokenize(&list_pages);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;

    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(html, "<p>TODO: module ListPages</p>");
    assert!(
        matches!(
            tree.elements.as_slice(),
            [Element::Module(module)]
                if matches!(module.as_ref(), Module::ListPages { body, .. } if body == "[[ul]][[li]]\\\nhello\\\n[[/li]][[/ul]]\\")
        ),
        "{tree:#?}",
    );

    let mut css = "[[module CSS]]\nbody { color: red; }\\\n[[/module]]".to_owned();
    ftml::preprocess_for_layout(&mut css, Layout::Wikidot);
    let tokenization = ftml::tokenize(&css);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        matches!(
            tree.elements.as_slice(),
            [Element::Module(module)]
                if matches!(module.as_ref(), Module::Css { body, .. } if body == "body { color: red; }\\")
        ),
        "{tree:#?}",
    );

    let mut combined =
        "[[module ListPages prependLine=\"|| a ||\"]]\"]]\n|| b ||\\\n[[/module]]"
            .to_owned();
    ftml::preprocess_for_layout(&mut combined, Layout::Wikidot);
    let tokenization = ftml::tokenize(&combined);
    let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(
        matches!(
            tree.elements.as_slice(),
            [Element::Module(module)] if matches!(module.as_ref(), Module::ListPages { body, .. } if body == "|| b ||\\")
        ),
        "{tree:#?}",
    );

    let mut unclosed = "[[module ListPages]]\nfoo\\\nbar".to_owned();
    ftml::preprocess_for_layout(&mut unclosed, Layout::Wikidot);
    assert!(unclosed.contains("foobar"), "{unclosed:?}");
}

#[test]
fn wikidot_module_triple_close_bracket_absorbs_extra_brackets() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    for input in [
        "[[module ListPages order=\"random\"]]]\n%%title%%\n[[/module]]",
        "[[module ListPages order=\"random\"]]]]\n%%title%%\n[[/module]]",
        "[[module ListPages limit=\"1\"]]]",
    ] {
        let tokenization = ftml::tokenize(input);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert!(errors.is_empty(), "{input:?}: {errors:#?}");
        assert_eq!(html, "<p>TODO: module ListPages</p>", "{input:?}");
    }
}

#[test]
fn wikidot_nested_empty_body_module_is_consumed_by_outer_module() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    let render = |input: &str| {
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokenization = ftml::tokenize(&source);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        let has_css_module = tree
            .elements
            .iter()
            .any(|el| matches!(el, Element::Module(module) if matches!(module.as_ref(), Module::Css { .. })));
        (
            has_css_module,
            HtmlRender.render(&tree, &page_info, &settings).body,
            errors,
        )
    };

    let (_, unknown_html, errors) =
        render("[[module NoSuchMod]]\nx\n[[module CSS]]\n[[/module]]\nafter");
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        unknown_html,
        concat!(
            r#"<div class="error-block">[[module <em>NoSuchMod</em>]] No such module, please "#,
            r#"<a href="https://www.wikidot.com/doc:modules" target="_blank">check available modules</a>"#,
            " and fix this page.</div><p>after</p>",
        ),
    );

    for input in [
        "[[module Rate]]\nx\n[[module CSS]]\n[[/module]]\nafter",
        "[[module Rate]]\nx\n[[module CSS]]\n   \n[[/module]]\nafter",
        "[[module Rate]]\nx\n[[module CSS]]\n\n[[/module]]\nafter",
        "[[module Rate]]\n[[module CSS]]\n[[/module]]\nafter",
        "[[module Rate]]\nx\n[[module ListPages limit=\"1\"]]\n[[/module]]\nafter",
        "[[module Rate]]\nx\n[[module NoSuchA]]\ny\n[[module CSS]]\n[[/module]]\nafter",
    ] {
        let (_, html, errors) = render(input);
        assert!(errors.is_empty(), "{input:?}: {errors:#?}");
        assert_eq!(html, "<p>TODO: module Rate</p><p>after</p>", "{input:?}");
    }

    let (_, listpages_html, errors) =
        render("[[module ListPages]]\n%%title%%\n[[module CSS]]\n[[/module]]\nafter");
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(listpages_html, "<p>TODO: module ListPages</p><p>after</p>");

    let (css_has_module, css_html, errors) = render(
        "[[module CSS]]\nbody { color: red; }\n[[module Rate]]\n[[/module]]\nafter",
    );
    assert!(errors.is_empty(), "{errors:#?}");
    assert!(css_has_module);
    assert_eq!(css_html, "<p>after</p>");

    // Control: non-empty inner body stays owned by the inner module.
    let (_, nonempty_html, errors) =
        render("[[module Rate]]\nx\n[[module CSS]]\ny\n[[/module]]\nafter");
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        nonempty_html,
        "<p>TODO: module Rate</p><p>x</p><p>after</p>",
    );

    // Control: zero-byte inner body with two closers lets the inner module
    // consume both closers, leaving the outer module empty and `x` visible.
    let (_, two_closers_zero, errors) =
        render("[[module Rate]]\nx\n[[module CSS]]\n[[/module]]\n[[/module]]\nafter");
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(
        two_closers_zero,
        "<p>TODO: module Rate</p><p>x</p><p>after</p>",
    );

    // Control: whitespace-only inner body re-emits the first closer, so the
    // outer module stops at the first closer and the second stays literal.
    let (_, two_closers_ws, _) = render(
        "[[module Rate]]\nx\n[[module CSS]]\n   \n[[/module]]\n[[/module]]\nafter",
    );
    assert_eq!(
        two_closers_ws,
        "<p>TODO: module Rate</p><p>[[/module]]<br />\nafter</p>",
    );
}

#[test]
fn wikidot_email_placeholder_counter_code_form_module() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let counter = |source: &str| {
        let mut source = source.to_owned();
        ftml::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = ftml::tokenize(&source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        let start = html.find('#').expect("email placeholder") + 1;
        let rest = &html[start..];
        let first = rest.find('\u{fffd}').expect("opening fffd") + "\u{fffd}".len();
        let digits = &rest[first..];
        let second = digits.find('\u{fffd}').expect("closing fffd");
        let reversed: String = digits[..second].chars().rev().collect();
        reversed.parse::<usize>().expect("numeric token index")
    };

    let cases: &[(&str, &str, usize)] = &[
        (
            "code_basic",
            "[[code]]\nline\n[[/code]]\n\n[reader@example.org [[$x$]]]",
            4,
        ),
        (
            "code_attrs",
            "[[code type=\"txt\"]]\nline\n[[/code]]\n\n[reader@example.org [[$x$]]]",
            4,
        ),
        (
            "code_mid_line_skip",
            "x [[code]]\nline\n[[/code]]\n\n[reader@example.org [[$x$]]]",
            7,
        ),
        (
            "code_bad_head",
            "[[codex]]\nline\n[[/code]]\n\n[reader@example.org [[$x$]]]",
            7,
        ),
        (
            "code_bad_rb",
            "[[code a]b]]\nline\n[[/code]]\n\n[reader@example.org [[$x$]]]",
            7,
        ),
        (
            "code_no_rb",
            "[[code a\nline\n[[/code]]\n\n[reader@example.org [[$x$]]]",
            7,
        ),
        (
            "code_no_close",
            "[[code]]\nline\n\n[reader@example.org [[$x$]]]",
            6,
        ),
        (
            "code_close_mid_line",
            "[[code]]\nline\n[[/code]]x\n\n[reader@example.org [[$x$]]]",
            7,
        ),
        (
            "code_nested",
            "[[code]]\n[[code]]\nn\n[[/code]]\n[[/code]]\n\n[reader@example.org [[$x$]]]",
            4,
        ),
        (
            "code_nested_demote",
            "[[code]]\n[[code]]\nn\n[[/code]]\n\n[reader@example.org [[$x$]]]",
            4,
        ),
        (
            "code_memo_body",
            "[[code]]\n[[code]]\na\n[[/code]]\n[[code]]\nb\n[[/code]]\n[[/code]]\n\n[reader@example.org [[$x$]]]",
            4,
        ),
        (
            "code_memo_fail",
            "[[code]]\n[[code]]\na\n[[/code]]\n[[code]]\nb\n[[/code]]\n\n[reader@example.org [[$x$]]]",
            4,
        ),
        (
            "code_eof_after_email",
            "[reader@example.org [[$x$]]]\n[[code]]\na\n[[/code]]",
            4,
        ),
        (
            "code_nested_eof",
            "[reader@example.org [[$x$]]]\n[[code]]\n[[code]]\na\n[[/code]]",
            4,
        ),
        (
            "code_in_anchor",
            "[[a href=\"/z\"]]\n[[code]]\nT\n[[/code]]\n[[/a]]\n\n[reader@example.org [[$x$]]]",
            9,
        ),
        (
            "code_shields_raw",
            "[[code]]\n@@raw@@ @<ang>@\n[[/code]]\n\n[reader@example.org [[$x$]]]",
            4,
        ),
        (
            "form_basic",
            "[[form]]\nx: 1\n[[/form]]\n\n[reader@example.org [[$x$]]]",
            10,
        ),
        (
            "form_mid_line_skip",
            "x [[form]]\nx: 1\n[[/form]]\n\n[reader@example.org [[$x$]]]",
            7,
        ),
        (
            "form_no_nl",
            "[[form]]x: 1\n[[/form]]\n\n[reader@example.org [[$x$]]]",
            6,
        ),
        (
            "form_ws_no_nl",
            "[[form]] x: 1\n[[/form]]\n\n[reader@example.org [[$x$]]]",
            6,
        ),
        (
            "form_close_trailing",
            "[[form]]\nx: 1\n[[/form]] tail\n\n[reader@example.org [[$x$]]]",
            7,
        ),
        (
            "form_no_close",
            "[[form]]\nx: 1\n\n[reader@example.org [[$x$]]]",
            6,
        ),
        (
            "form_with_code",
            "[[form]]\na\n[[code]]\nx\n[[/code]]\nb\n[[/form]]\n\n[reader@example.org [[$x$]]]",
            19,
        ),
        (
            "form_with_module",
            "[[form]]\na\n[[module M]]\nx\n[[/module]]\nb\n[[/form]]\n\n[reader@example.org [[$x$]]]",
            18,
        ),
        (
            "mod_raw_attr",
            "[[module M arg=\"@@k@@\"]]\nbody\n[[/module]]\n\n[reader@example.org [[$x$]]]",
            4,
        ),
        (
            "mod_raw_angle",
            "[[module M arg=\"@<k>@\"]]\nbody\n[[/module]]\n\n[reader@example.org [[$x$]]]",
            4,
        ),
        (
            "mod_rawold",
            "[[module M arg=\"``k``\"]]\nbody\n[[/module]]\n\n[reader@example.org [[$x$]]]",
            4,
        ),
        (
            "mod_unclosed",
            "[[module M arg=\"@@k@@\"]]\nno closer @@p@@\n\n[reader@example.org [[$x$]]]",
            7,
        ),
        (
            "mod_ws_body",
            "[[module M]]\n\n[[/module]]\n\n[reader@example.org [[$x$]]]",
            6,
        ),
        (
            "mod_with_code",
            "[[module M arg=\"@@k@@\"]]\n[[code]]\nline\n[[/code]]\n[[/module]]\n\n[reader@example.org [[$x$]]]",
            6,
        ),
        (
            "mod_with_form_swallow",
            "[[module M]]\n[[form]]\nx: 1\n[[/form]]\n[[/module]]\n\n[reader@example.org [[$x$]]]",
            4,
        ),
        (
            "mod_with_form_and_code",
            "[[module M]]\n[[form]]\nline\n[[/form]]\n[[code]]\nv\n[[/code]]\n[[/module]]\n\n[reader@example.org [[$x$]]]",
            13,
        ),
        (
            "mod_nested",
            "[[module M arg=\"@@k@@\"]]\n[[module Inner arg=\"@<t>@\"]]\n@@x@@\n[[/module]]\n[[/module]]\n\n[reader@example.org [[$x$]]]",
            5,
        ),
        (
            "mod654_lower",
            "[[module654 M arg=\"@@h@@\"]]\n@@t@@\n[[/module]]\n\n[reader@example.org [[$x$]]]",
            4,
        ),
        (
            "mod654_upper",
            "[[MODULE654 M h=\"@<1>@\"]]\n@@z@@\n[[/module]]\n\n[reader@example.org [[$x$]]]",
            4,
        ),
        (
            "mod_opener_spaces",
            "[[module M]]  \nbody\n[[/module]]\n\n[reader@example.org [[$x$]]]",
            4,
        ),
        (
            "mod_close_mid_line",
            "[[module M]]\nmid [[/module]]\n[[/module]]\n\n[reader@example.org [[$x$]]]",
            4,
        ),
        (
            "mod_no_nl_after_open",
            "[[module M]] body\n[[/module]]\n\n[reader@example.org [[$x$]]]",
            6,
        ),
        (
            "mod_ws_in_name",
            "[[module  M]]\nbody\n[[/module]]\n\n[reader@example.org [[$x$]]]",
            4,
        ),
        (
            "mod_nested_code_in_form",
            "[[module M]]\n[[form]]\na\n[[code]]\nf\n[[/code]]\nb\n[[/form]]\n[[/module]]\n\n[reader@example.org [[$x$]]]",
            5,
        ),
        (
            "mod_raw_after_form_survives",
            "[[module M]]\n[[form]]\nk: 1\n[[/form]]\nno closer\n\n[reader@example.org [[$x$]]]",
            12,
        ),
        (
            "code_unmatched_close_in_body",
            "[[code]]\n[[/code]]x\n[[/code]]\n\n[reader@example.org [[$x$]]]",
            4,
        ),
        (
            "code_attr_no_close",
            "[[code ]]x\n\n[reader@example.org [[$x$]]]",
            5,
        ),
        (
            "code_after_mod_no_close",
            "[[module M]]\nbody\n[[code]]\na\n[[/code]]\n\n[reader@example.org [[$x$]]]",
            7,
        ),
        (
            "mod_654_nested_tab",
            "[[module M]]\n[[module Inner]]\nx\n[[/module]]\n[[/module]]\n\n[reader@example.org [[$x$]]]",
            5,
        ),
        (
            "mod_654_no_closer",
            "[[module M]]\n[[module Inner]]\nx\n\n[reader@example.org [[$x$]]]",
            7,
        ),
        (
            "form_close_then_real",
            "[[form]]\na\n[[/form]] x\n[[/form]]\n\n[reader@example.org [[$x$]]]",
            12,
        ),
        (
            "code_eof_no_rb",
            "[reader@example.org [[$x$]]]\n[[code]]\na\n[[/code]]\n[[code x",
            5,
        ),
        (
            "code_memo_cache",
            "[[code]]\n[[code]]\na\n[[/code]]\n[[code]]\nb\n[[/code]]\n[[code]]\nc\n[[/code]]\n\n[reader@example.org [[$x$]]]",
            4,
        ),
        (
            "code_memo_retry",
            "[[code]]\n[[code]]\na\n[[/code]]\n[[code]]\nb\n[[/code]]x\n\n[reader@example.org [[$x$]]]",
            7,
        ),
        (
            "code_memo_retry2",
            "[[code]]\n[[code]]\n[[code]]\na\n[[/code]]x\n[[/code]]\n[[code]]\nb\n[[/code]]x\n\n[reader@example.org [[$x$]]]",
            7,
        ),
        (
            "mod_empty_name",
            "[[module ]]\n\n[reader@example.org [[$x$]]]",
            5,
        ),
        (
            "mod_bad_after_name",
            "[[module M@]]\n\n[reader@example.org [[$x$]]]",
            5,
        ),
        (
            "mod654_nested_spaces",
            "[[module M]] \n[[module Inner]]\nx\n[[/module]]\n[[/module]]\n\n[reader@example.org [[$x$]]]",
            5,
        ),
    ];
    for &(id, source, expected) in cases {
        assert_eq!(counter(source), expected, "case {id}");
    }
    let counter_raw = |source: &str| {
        let tokenization = ftml::tokenize(source);
        let (tree, _) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        let start = html.find('#').expect("email placeholder") + 1;
        let rest = &html[start..];
        let first = rest.find('\u{fffd}').expect("opening fffd") + "\u{fffd}".len();
        let digits = &rest[first..];
        let second = digits.find('\u{fffd}').expect("closing fffd");
        let reversed: String = digits[..second].chars().rev().collect();
        reversed.parse::<usize>().expect("numeric token index")
    };
    assert_eq!(
        counter_raw(
            "[[module654 M arg=\"@@h@@\"]]\n@@t@@\n[[/module]]\n\n[reader@example.org [[$x$]]]"
        ),
        4,
    );
    assert_eq!(
        counter_raw(
            "[[module654 M]] \nbody\n[[/module]]\n\n[reader@example.org [[$x$]]]"
        ),
        4,
    );
    assert_eq!(
        counter_raw("[[module654 @bad]]\n\n[reader@example.org [[$x$]]]"),
        5,
    );
}

#[test]
fn refcorr371_module654_single_line_html_reemits_body_and_closer() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |input: &str| {
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokenization = ftml::tokenize(&source);
        let (tree, errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        (HtmlRender.render(&tree, &page_info, &settings).body, errors)
    };

    for (input, expect_iframe, expect_closer) in [
        (
            "[[module654 test/mod]]\n[[html]]x[[/html]]\n[[/module]]",
            true,
            true,
        ),
        (
            "[[module654 test/mod]]\n[[html]][[/html]]\n[[/module]]",
            true,
            true,
        ),
        (
            "[[module654 test/mod]]\n[[html]]\nx\n[[/html]]\n[[/module]]",
            true,
            true,
        ),
        (
            "[[module nope]]\n[[html]]x[[/html]]\n[[/module]]",
            true,
            true,
        ),
        (
            "[[module nope]]\n@@[[html]]x[[/html]]@@\n[[/module]]",
            false,
            false,
        ),
        (
            "[[module nope]]\n[[code]]\n[[html]]x[[/html]]\n[[/code]]\n[[/module]]",
            false,
            true,
        ),
    ] {
        let (html, _errors) = render(input);
        assert!(html.contains("No such module"), "{input:?}: {html}");
        assert_eq!(
            html.contains("html-block-iframe"),
            expect_iframe,
            "{input:?}: iframe mismatch in {html}"
        );
        assert_eq!(
            html.contains("[[/module]]"),
            expect_closer,
            "{input:?}: closer mismatch in {html}"
        );
    }
}

#[test]
fn refcorr372_zero_byte_empty_module_follows_multipass_module654_boundaries() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let render = |input: &str| {
        let mut source = input.to_owned();
        ftml::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokenization = ftml::tokenize(&source);
        let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };
    let render_raw = |input: &str| {
        let tokenization = ftml::tokenize(input);
        let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    };
    let error_names = |html: &str| -> Vec<String> {
        let mut out = Vec::new();
        let needle = "[[module <em>";
        let mut rest = html;
        while let Some(pos) = rest.find(needle) {
            let after = &rest[pos + needle.len()..];
            let end = after.find("</em>]]").expect("closing em");
            out.push(after[..end].to_owned());
            rest = &after[end + "</em>]]".len()..];
        }
        out
    };

    let triple_source = "[[module nope]]\n[[/module]]\ntrail1\n[[module nope]]\n[[/module]]\n[[module nope2]]\n[[/module]]\ntrail2";
    let runtime_pair_source =
        "[[module Members]]\n[[/module]]\n[[module CountPages]]\n[[/module]]\ntrail";

    let cases: &[(&str, &str, &[&str], bool, bool)] = &[
        (
            "triple_empty",
            triple_source,
            &["nope", "nope2"],
            true,
            false,
        ),
        (
            "stage2_opq",
            "[[a href=\"#x\"]]\n[[module nope]]\n[[/module]]\ntrail[[/a]]\n\n[[a href=\"#x\"]]\n[[module nope]]\n[[/module]]\n[[module nope2]]\n[[/module]]\ntrail\n[[/a]]",
            &["nope", "nope2"],
            true,
            false,
        ),
        (
            "pair_empty",
            "[[module nope]]\n[[/module]]\n[[module nope2]]\n[[/module]]\ntrail",
            &["nope"],
            false,
            false,
        ),
        (
            "pair_empty_mid",
            "[[module nope]]\n[[/module]]\nmid\n[[module nope2]]\n[[/module]]\ntrail",
            &["nope"],
            false,
            false,
        ),
        (
            "pair_empty_body2",
            "[[module nope]]\n[[/module]]\n[[module nope2]]\nx\n[[/module]]\ntrail",
            &["nope", "nope2"],
            true,
            false,
        ),
        (
            "quad_empty",
            "[[module a]]\n[[/module]]\n[[module b]]\n[[/module]]\n[[module c]]\n[[/module]]\n[[module d]]\n[[/module]]\ntrail",
            &["a"],
            false,
            false,
        ),
        (
            "empty_then_body",
            "[[module a]]\n[[/module]]\n[[module b]]\nx\n[[/module]]\n[[/module]]\ntrail",
            &["a"],
            false,
            false,
        ),
        (
            "empty_then_trail_then_nonempty",
            "[[module a]]\n[[/module]]\ntrail\n[[module b]]\nx\n[[/module]]\ntrail2",
            &["a", "b"],
            true,
            false,
        ),
        (
            "empty_then_empty_c_html",
            "[[module a]]\n[[/module]]\ntrail1\n[[module b]]\n[[/module]]\n[[module c]]\n[[html]]x[[/html]]\n[[/module]]\ntrail2",
            &["a", "c"],
            true,
            true,
        ),
        (
            "triple_b_code",
            "[[module a]]\n[[/module]]\ntrail1\n[[module b]]\n[[code]]\nx\n[[/code]]\n[[/module]]\n[[module c]]\n[[/module]]\ntrail2",
            &["a", "c"],
            true,
            false,
        ),
        (
            "empty_then_nested_inline_inner",
            "[[module a]]\n[[/module]]\n[[module b]]\n[[module c]]x[[/module]]\n[[/module]]\ntrail",
            &["a", "b", "c"],
            true,
            false,
        ),
        (
            "nested_inline_inner_only",
            "[[module b]]\n[[module c]]x[[/module]]\n[[/module]]\ntrail",
            &["b", "c"],
            false,
            false,
        ),
        (
            "nested_inline_inner_with_inline_html",
            "[[module b]]\n[[module c]][[html]]x[[/html]][[/module]]\n[[/module]]\ntrail",
            &["b", "c"],
            false,
            false,
        ),
        (
            "nested_empty_inline_inner",
            "[[module b]]\n[[module c]][[/module]]\n[[/module]]\ntrail",
            &["b", "c"],
            false,
            false,
        ),
        (
            "r35_mod654_html",
            "[[module outer]]\n[[module inner]]\nx\n[[/module]]\n[[html]]\n<b>hi</b>\n[[/html]]\n[[/module]]",
            &["outer"],
            false,
            false,
        ),
        (
            "empty_then_closer_in_raw",
            "[[module a]]\n[[/module]]\n@@[[/module]]@@\ntrail",
            &["a"],
            true,
            false,
        ),
        (
            "empty_then_closer_in_code",
            "[[module a]]\n[[/module]]\n[[code]]\n[[/module]]\n[[/code]]\ntrail",
            &["a"],
            true,
            false,
        ),
        (
            "empty_then_closer_in_html",
            "[[module a]]\n[[/module]]\n[[html]]\n[[/module]]\n[[/html]]\ntrail",
            &["a"],
            true,
            true,
        ),
        (
            "empty_then_inline_no_nl",
            "[[module a]]\n[[/module]]\n[[module b]][[/module]]\ntrail",
            &["a"],
            true,
            false,
        ),
        (
            "empty_crlf_pair",
            "[[module a]]\r\n[[/module]]\r\n[[module b]]\r\n[[/module]]\r\ntrail",
            &["a"],
            false,
            false,
        ),
        (
            "empty_then_spaced_opener",
            "[[module a]] \n[[/module]]\n[[module b]] \n[[/module]]\ntrail",
            &["a"],
            false,
            false,
        ),
        (
            "empty_two_spaces_inner",
            "[[module a]]\n[[/module]]\n[[module  b]]\n[[/module]]\ntrail",
            &["a"],
            false,
            false,
        ),
        (
            "six_empty",
            "[[module a]]\n[[/module]]\n[[module b]]\n[[/module]]\n[[module c]]\n[[/module]]\n[[module d]]\n[[/module]]\n[[module e]]\n[[/module]]\n[[module f]]\n[[/module]]\ntrail",
            &["a"],
            false,
            false,
        ),
        ("empty_runtime_pair", runtime_pair_source, &[], false, false),
        (
            "empty_rate_pair",
            "[[module Rate]]\n[[/module]]\n[[module CountPages]]\n[[/module]]\ntrail",
            &[],
            false,
            false,
        ),
        (
            "empty_then_form_closer",
            "[[module a]]\n[[/module]]\n[[form]]\n[[/module]]\n[[/form]]\ntrail",
            &["a"],
            true,
            false,
        ),
        (
            "empty_args_pair",
            "[[module a foo=\"1\"]]\n[[/module]]\n[[module b bar=\"2\"]]\n[[/module]]\ntrail",
            &["a"],
            false,
            false,
        ),
        (
            "two_empty_chains",
            "[[module a]]\n[[/module]]\ntrail\n[[module b]]\nx\n[[/module]]\n[[module c]]\n[[/module]]\n[[module d]]\n[[/module]]\ntrail2",
            &["a", "d"],
            true,
            false,
        ),
        (
            "two_empty_chains_cache_hit",
            "[[module a]]\n[[/module]]\ntrail\n[[module b]]\nx\n[[/module]]\n[[/module]]\n[[module c]]\n[[/module]]\n[[module d]]\n[[/module]]\ntrail2",
            &["a", "c"],
            false,
            false,
        ),
        (
            "empty_upper_single",
            "[[MODULE A]]\n[[/MODULE]]\ntrail",
            &["A"],
            true,
            false,
        ),
        (
            "empty_upper_pair",
            "[[MODULE A]]\n[[/MODULE]]\n[[MODULE B]]\n[[/MODULE]]\ntrail",
            &[],
            true,
            false,
        ),
        (
            "empty_upper_triple",
            "[[MODULE A]]\n[[/MODULE]]\n[[MODULE B]]\n[[/MODULE]]\n[[MODULE C]]\n[[/MODULE]]\ntrail",
            &["C"],
            true,
            false,
        ),
    ];

    for &(id, source, expected_errors, expect_closer, expect_iframe) in cases {
        let html = render(source);
        assert_eq!(error_names(&html), expected_errors, "{id}: {html}");
        assert_eq!(
            html.to_ascii_lowercase().contains("[[/module]]"),
            expect_closer,
            "{id}: closer mismatch in {html}"
        );
        assert_eq!(
            html.contains("html-block-iframe"),
            expect_iframe,
            "{id}: iframe mismatch in {html}"
        );
        if id == "triple_empty" {
            assert!(!html.contains("trail1"), "{html}");
            assert!(html.contains("trail2"), "{html}");
        } else if id == "pair_empty" {
            assert!(html.ends_with("<p>trail</p>"), "{html}");
        } else if id == "empty_runtime_pair" {
            assert!(html.contains("TODO: module Members"), "{html}");
            assert!(!html.contains("TODO: module CountPages"), "{html}");
        }
    }

    let raw_cases: &[(&str, &str, &[&str], bool)] = &[
        (
            "raw_mod654_inner",
            "[[module a]]\n[[/module]]\n[[module654 b]]\n[[/module]]\ntrail",
            &["a"],
            false,
        ),
        (
            "raw_mod654x_inner",
            "[[module a]]\n[[/module]]\n[[module654x b]]\n[[/module]]\ntrail",
            &["a"],
            false,
        ),
        (
            "raw_mod654x_after",
            "[[module a]]\n[[/module]]\n[[module b]]\n[[/module]]\n[[module654x c]]\n[[/module]]\ntrail",
            &["a", "b"],
            true,
        ),
        (
            "raw_mod654x_before",
            "[[module654x c]]\n[[module a]]\n[[/module]]\n[[module b]]\n[[/module]]\ntrail",
            &["a"],
            false,
        ),
        (
            "raw_unclosed_head_eof",
            "[[module a]]\n[[/module]]\n[[module b]]\n[[/module]]\n[[module cdef ",
            &["a"],
            false,
        ),
        (
            "raw_inline_eof",
            "[[module a]]\n[[/module]]\n[[module b]]\n[[/module]]\n[[module c]]x",
            &["a"],
            false,
        ),
        (
            "raw_x_y_z_w",
            "[[module x]]\n[[/module]]\n[[module y]]\n[[/module]]\n[[module z]]\n[[module w]]\n[[/module]]\n[[/module]]\ntrail",
            &["x", "z", "w"],
            false,
        ),
        (
            "raw_unclosed_head_inner",
            "[[module a]]\n[[/module]]\n[[module b\n[[/module]]\ntrail",
            &["a", "b"],
            true,
        ),
        (
            "raw_triple_nested",
            "[[module a]]\n[[/module]]\n[[module b]]\n[[module c]]\n[[module d]]\n[[/module]]\n[[/module]]\ntrail",
            &["a", "b", "c", "d"],
            true,
        ),
        (
            "raw_double_inline",
            "[[module a]]\n[[/module]]\n[[module b]]\n[[module c]][[module d]]x[[/module]]\n[[/module]]\n[[/module]]\ntrail",
            &["a"],
            false,
        ),
        (
            "raw_crlf_inline_inner",
            "[[module a]]\r\n[[/module]]\r\n[[module b]]\r\n[[module c]]x[[/module]]\r\n[[/module]]\r\ntrail",
            &["a", "b", "c"],
            true,
        ),
        (
            "raw_crlf_triple_nested",
            "[[module a]]\r\n[[/module]]\r\n[[module b]]\r\n[[module c]]\r\n[[/module]]\r\n[[/module]]\r\ntrail",
            &["a", "b", "c"],
            true,
        ),
        (
            "raw_double_space_outer",
            "[[module  a]]\n[[/module]]\n[[module b]]\n[[/module]]\ntrail",
            &["a"],
            false,
        ),
        (
            "raw_double_tab_outer",
            "[[module\ta]]\n[[/module]]\n[[module b]]\n[[/module]]\ntrail",
            &["a"],
            false,
        ),
        (
            "css_empty_then_nope",
            "[[module css]]\n[[/module]]\n[[module nope]]\n[[/module]]\ntrail",
            &[],
            false,
        ),
        (
            "css_empty_nope_nonempty_2close",
            "[[module css]]\n[[/module]]\n[[module nope]]\nbody\n[[/module]]\n[[/module]]\ntrail",
            &[],
            false,
        ),
        (
            "css_empty_nope_empty_2close",
            "[[module css]]\n[[/module]]\n[[module nope]]\n[[/module]]\n[[/module]]\ntrail",
            &["nope"],
            true,
        ),
    ];

    for &(id, source, expected_errors, expect_closer) in raw_cases {
        let html = render_raw(source);
        assert_eq!(error_names(&html), expected_errors, "{id}: raw {html}");
        assert_eq!(
            html.to_ascii_lowercase().contains("[[/module]]"),
            expect_closer,
            "{id}: raw closer mismatch in {html}"
        );
        if id == "raw_double_space_outer" {
            assert!(html.ends_with("<p>trail</p>"), "{id}: raw {html}");
        }
        if id == "css_empty_then_nope" {
            assert_eq!(html, "<p>trail</p>", "{id}: raw {html}");
        }
    }

    let css_empty_show = render_raw(
        "[[module css show=\"true\"]]\n[[/module]]\n.kept { color: red; }\n[[/module]]",
    );
    assert!(
        css_empty_show.contains("<div class=\"code\">"),
        "{css_empty_show}"
    );
}
