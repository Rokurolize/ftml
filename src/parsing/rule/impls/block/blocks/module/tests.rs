use super::*;
use crate::data::PageInfo;
use crate::layout::Layout;
use crate::settings::{WikitextMode, WikitextSettings};
use crate::tree::{Module, RawModuleArgument};
use std::borrow::Cow;

fn raw_argument<'t>(name: &'t str, value: &'t str) -> RawModuleArgument<'t> {
    RawModuleArgument {
        name: Cow::Borrowed(name),
        value: Cow::Borrowed(value),
    }
}

#[test]
fn wikidot_count_pages_keeps_standard_runtime_ownership() {
    let page = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    for (source, expected_body, expected_argument) in [
        ("[[module CountPages]]", "", None),
        ("[[module Countpages]]", "", None),
        (
            "[[module CountPages category=\"fragment\"]]\n%%total%%\n[[/module]]",
            "%%total%%",
            Some("fragment"),
        ),
    ] {
        let tokens = crate::tokenize(source);
        let (tree, errors) = crate::parse(&tokens, &page, &settings).into();
        assert!(errors.is_empty(), "{source:?}: {errors:#?}");
        let modules = tree.module_invocations(Layout::Wikidot);
        let expected = Module::CountPages {
            arguments: expected_argument
                .map(|value| raw_argument("category", value))
                .into_iter()
                .collect(),
            body: Cow::Borrowed(expected_body),
        };
        assert_eq!(
            modules.iter().map(|item| item.module).collect::<Vec<_>>(),
            [&expected],
            "{source:?}"
        );
    }
}

#[test]
fn list_pages_recovers_a_final_open_quote_and_owns_its_raw_closer() {
    let page = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    for head in [
        r#"name="未完]"#,
        r#"name="未完]]"#,
        r#"name="未完] ]"#,
        r#"name="未完"#,
    ] {
        let source = format!(
            "[[module ListPages limit=\"1\" {head}\nDISCARDED ROW\n[[/module]]\n\n[[module ListPages limit=\"2\"]]\nkept row\n[[/module]]"
        );
        let tokens = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokens, &page, &settings).into();
        let modules = tree.module_invocations(Layout::Wikidot);
        let recovered = Module::ListPages {
            arguments: vec![raw_argument("limit", "1")],
            body: Cow::Borrowed(""),
            legacy_tail: Cow::Borrowed("\nDISCARDED ROW\n[[/module]]"),
        };
        let later = Module::ListPages {
            arguments: vec![raw_argument("limit", "2")],
            body: Cow::Borrowed("kept row"),
            legacy_tail: Cow::Borrowed(""),
        };
        assert_eq!(
            modules.iter().map(|item| item.module).collect::<Vec<_>>(),
            [&recovered, &later],
            "{source:?}"
        );
    }
}

#[test]
fn list_pages_inline_head_comment_does_not_own_arguments() {
    let page = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = "[[module ListPages name=\"界\"[!-- ignored=\"no\" --] limit=\"1\"]]\nkept row\n[[/module]]";
    let tokens = crate::tokenize(source);
    let (tree, _) = crate::parse(&tokens, &page, &settings).into();
    let modules = tree.module_invocations(Layout::Wikidot);
    let expected = Module::ListPages {
        arguments: vec![raw_argument("name", "界"), raw_argument("limit", "1")],
        body: Cow::Borrowed("kept row"),
        legacy_tail: Cow::Borrowed(""),
    };
    assert_eq!(
        modules.iter().map(|item| item.module).collect::<Vec<_>>(),
        [&expected]
    );
}

#[test]
fn list_pages_recovery_leaves_non_immediate_and_literal_closers_unclaimed() {
    let page = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    for source in [
        "[[module ListPages name=\"unterminated]]\nordinary [[div]]\n[[/module]]",
        "[[module ListPages name=\"unterminated]]\n@@[[/module]]@@",
        "[[module ListPages name=\"unterminated]]\n[!--\n[[/module]]\n--]",
        "[[module ListPages name=\"unterminated]]\n@@\n[[/module]]\n@@",
        "[[module ListPages name=\"unterminated]]\n@<\n[[/module]]\n>@",
        "[[module ListPages name=\"unterminated]]\n[[/module]]]",
        "@@[[module ListPages name=\"unterminated]]@@\n[[/module]]",
        "[[module ListPages name=\"unterminated]]\nno closer",
    ] {
        let tokens = crate::tokenize(source);
        let (tree, _) = crate::parse(&tokens, &page, &settings).into();
        assert!(
            tree.module_invocations(Layout::Wikidot).iter().all(|item| {
                !matches!(item.module, Module::ListPages { legacy_tail, .. } if !legacy_tail.is_empty())
            }),
            "{source:?}: {tree:#?}"
        );
    }
}
#[test]
fn module_rule_metadata_helpers_cover_debug_and_rule() {
    let rule = modules::MODULE_RATE.rule();
    assert_eq!(rule.name(), "module-rate");

    let debug = format!("{:?}", modules::MODULE_RATE);
    assert!(debug.contains("ModuleRule"));
    assert!(debug.contains("module-rate"));
    assert!(debug.contains("accepts_names"));
    assert!(debug.contains("parse_fn"));
}

#[test]
#[should_panic(expected = "Pseudo rule for this module should not be executed directly")]
fn module_rule_pseudo_rule_panics_when_executed() {
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let tokenization = crate::tokenize("[[module Rate]]");
    let mut parser = Parser::new(&tokenization, &page_info, &settings);

    let _ = modules::MODULE_RATE.rule().try_consume(&mut parser);
}

#[test]
fn list_pages_unterminated_head_with_complete_arguments_owns_the_next_raw_closer() {
    let page = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = "[[module ListPages limit=\"1\"\n\n[[/module]]\nremaining text";
    let tokens = crate::tokenize(source);
    let (tree, _) = crate::parse(&tokens, &page, &settings).into();
    let modules = tree.module_invocations(Layout::Wikidot);
    assert!(
        matches!(modules.as_slice(), [item] if matches!(item.module, Module::ListPages { arguments, body, legacy_tail }
            if arguments.len() == 1 && arguments[0].value == "1" && body.is_empty() && legacy_tail == "\n\n[[/module]]")),
        "{tree:#?}"
    );
}

#[test]
fn list_pages_unterminated_head_recovers_camel_case_arguments() {
    let page = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    for source in [
        "[[module ListPages tags=\"+hiscon2017\" perPage=\"100\" order=\"评分：]\n* row\n[[/module]]",
        "[[module ListPages perPage=\"100\" prependLine=\"row\"\n\n[[/module]]",
    ] {
        let tokens = crate::tokenize(source);
        let (tree, _) = crate::parse(&tokens, &page, &settings).into();
        let modules = tree.module_invocations(Layout::Wikidot);
        assert!(
            matches!(modules.as_slice(), [item] if matches!(item.module, Module::ListPages { arguments, .. }
                if arguments.iter().any(|argument| argument.name == "perPage")
                    && (source.contains("prependLine")
                        || arguments.iter().any(|argument| argument.name == "tags")))),
            "{source}: {tree:#?}"
        );
        if source.contains("prependLine") {
            let [item] = modules.as_slice() else {
                panic!("{source}: {tree:#?}");
            };
            let Module::ListPages { arguments, .. } = &item.module else {
                panic!("{source}: {tree:#?}");
            };
            assert!(
                arguments
                    .iter()
                    .any(|argument| argument.name == "prependLine"
                        && argument.value == "row"),
                "{source}: {arguments:#?}"
            );
        }
    }
}

#[test]
fn count_pages_has_a_typed_body_in_wikijump_layout() {
    let page = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let source = "[[module CountPages category=\"fragment\"]]\n%%total%%\n[[/module]]";
    let tokens = crate::tokenize(source);
    let (tree, errors) = crate::parse(&tokens, &page, &settings).into();
    assert!(errors.is_empty(), "{errors:#?}");
    let modules = tree.module_invocations(Layout::Wikijump);
    assert!(
        matches!(modules.as_slice(), [item] if matches!(item.module, Module::CountPages { arguments, body }
            if arguments.len() == 1 && arguments[0].value == "fragment" && body.trim() == "%%total%%")),
        "{tree:#?}"
    );
}
