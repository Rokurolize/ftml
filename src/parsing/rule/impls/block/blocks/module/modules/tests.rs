use crate::data::PageInfo;
use crate::layout::Layout;
use crate::settings::{WikitextMode, WikitextSettings};
use crate::tree::{Element, Module, RawModuleArgument};
use std::borrow::Cow;

#[test]
fn scss_module_preserves_arguments_body_and_invocation() {
    let source = "[[module SCSS show=\"true\" disable=\"true\"]]\n$color: red;\n.x { color: $color; }\n[[/module]]";
    let tokens = crate::tokenize(source);
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let (tree, errors) = crate::parse(&tokens, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:#?}");
    assert!(matches!(
        tree.elements.as_slice(),
        [Element::Module(module)]
            if matches!(module.as_ref(), Module::Css { arguments, body, is_scss: true }
                if arguments == &[
                    RawModuleArgument {
                        name: Cow::Borrowed("show"),
                        value: Cow::Borrowed("true"),
                    },
                    RawModuleArgument {
                        name: Cow::Borrowed("disable"),
                        value: Cow::Borrowed("true"),
                    },
                ] && body == "$color: red;\n.x { color: $color; }")
    ));
    let invocations = tree.module_invocations(Layout::Wikidot);
    assert_eq!(invocations.len(), 1);
    assert_eq!(invocations[0].id, crate::render::ModuleInvocationId(0));
    assert!(matches!(
        invocations[0].module,
        Module::Css { is_scss: true, .. }
    ));
}

#[test]
fn wikidot_runtime_modules_preserve_raw_arguments_and_body() {
    let source = "[[module BanSearch query=\"red\" extra=\"x\"]]\nbody\n[[/module]]";
    let tokens = crate::tokenize(source);
    let page_info = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let (tree, errors) = crate::parse(&tokens, &page_info, &settings).into();

    assert!(errors.is_empty(), "{errors:#?}");
    assert!(matches!(
        tree.elements.as_slice(),
        [Element::Module(module)]
            if matches!(module.as_ref(), Module::Runtime { name, arguments, body }
                if name == "BanSearch"
                    && arguments == &[
                        RawModuleArgument {
                            name: Cow::Borrowed("query"),
                            value: Cow::Borrowed("red"),
                        },
                        RawModuleArgument {
                            name: Cow::Borrowed("extra"),
                            value: Cow::Borrowed("x"),
                        },
                    ]
                    && body == "body")
    ));
    let invocations = tree.module_invocations(Layout::Wikidot);
    assert_eq!(invocations.len(), 1);
    assert_eq!(invocations[0].id, crate::render::ModuleInvocationId(0));
    assert!(matches!(
        invocations[0].module,
        Module::Runtime { name, .. } if name == "BanSearch"
    ));
}
