/*
 * parsing/rule/impls/block/blocks/module/modules/rate.rs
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

use super::prelude::*;
use crate::parsing::rule::impls::block::blocks::{
    consume_wikidot_module_boundary_body, wikidot_module_body_blank,
};

pub const MODULE_RATE: ModuleRule = ModuleRule {
    name: "module-rate",
    accepts_names: &["Rate"],
    parse_fn,
    reads_body: true,
    owns_opener_line: false,
};

fn parse_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
    name: &'t str,
    arguments: Arguments<'t>,
    _opener_start: usize,
) -> ParseResult<'r, 't, ModuleParseOutput<'t>> {
    debug!("Parsing rate module");
    assert_module_name(&MODULE_RATE, name);

    let body = if parser.settings().layout.legacy() {
        let body = consume_wikidot_module_boundary_body(parser).or_else(|| {
            let mut probe = parser.clone();
            probe.module_line_start_closer = true;
            let body = probe.get_wikidot_module_optional_body(&BLOCK_MODULE).ok()?;
            parser.update(&probe);
            Some(body)
        });
        match body {
            Some(body) if !wikidot_module_body_blank(&body) => Some(body),
            _ => {
                let _ = parser.take_wikidot_module_empty_body();
                None
            }
        }
    } else {
        None
    };

    ok!(false; Module::Rate {
        arguments: arguments.into_raw_vec(),
        body,
    })
}

#[cfg(test)]
mod tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{Element, Module, RawModuleArgument};
    use std::borrow::Cow;

    #[test]
    fn rate_module_captures_arguments_and_optional_wikidot_body() {
        let page_info = PageInfo::dummy();
        let wikidot = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let wikijump = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);

        let src_star = "[[module Rate mode=\"stars\"]]\n* star\n[[/module]] trailing";
        let tokens = crate::tokenize(src_star);
        let (tree, errors) = crate::parse(&tokens, &page_info, &wikidot).into();
        assert!(errors.is_empty(), "{errors:#?}");
        assert!(matches!(
            tree.elements.first(),
            Some(Element::Module(module))
                if matches!(
                    module.as_ref(),
                    Module::Rate { arguments, body }
                        if arguments == &[RawModuleArgument {
                            name: Cow::Borrowed("mode"),
                            value: Cow::Borrowed("stars"),
                        }]
                        && body.as_deref() == Some("* star")
                )
        ));

        let src_empty = "[[module Rate]]\n[[/module]]";
        let tokens = crate::tokenize(src_empty);
        let (tree, _errors) = crate::parse(&tokens, &page_info, &wikidot).into();
        assert!(matches!(
            tree.elements.first(),
            Some(Element::Module(module))
                if matches!(
                    module.as_ref(),
                    Module::Rate { arguments, body }
                        if arguments.is_empty() && body.is_none()
                )
        ));

        let src_wj = "[[module Rate mode=\"stars\"]]";
        let tokens = crate::tokenize(src_wj);
        let (tree, errors) = crate::parse(&tokens, &page_info, &wikijump).into();
        assert!(errors.is_empty(), "{errors:#?}");
        assert!(matches!(
            tree.elements.first(),
            Some(Element::Module(module))
                if matches!(
                    module.as_ref(),
                    Module::Rate { arguments, body }
                        if arguments.len() == 1 && body.is_none()
                )
        ));

        let src_nbsp = "[[module Rate]]\n\u{a0}\n[[/module]]\nafter";
        let tokens = crate::tokenize(src_nbsp);
        let (tree, errors) = crate::parse(&tokens, &page_info, &wikidot).into();
        assert!(errors.is_empty(), "{errors:#?}");
        assert!(matches!(
            tree.elements.first(),
            Some(Element::Module(module))
                if matches!(module.as_ref(), Module::Rate { body: Some(_), .. })
        ));
        let debug = format!("{tree:?}");
        assert!(!debug.contains("[[/module]]"), "{debug}");
        assert!(debug.contains("after"), "{debug}");

        let src_form = concat!(
            "[[module Rate]]\n",
            "[[form]]\n",
            "[[/module]]\n",
            "[[/form]]\n",
            "[[/module]]\n",
            "after form",
        );
        let tokens = crate::tokenize(src_form);
        let (tree, errors) = crate::parse(&tokens, &page_info, &wikidot).into();
        assert!(errors.is_empty(), "{errors:#?}");
        assert!(
            matches!(
                tree.elements.first(),
                Some(Element::Module(module))
                    if matches!(
                        module.as_ref(),
                        Module::Rate { body: Some(body), .. }
                            if body.contains("[[form]]") && body.contains("[[/form]]")
                    )
            ),
            "{tree:?}"
        );
        #[cfg(feature = "html")]
        {
            let output =
                crate::render::html::HtmlRender.render(&tree, &page_info, &wikidot);
            assert!(output.body.contains("after form"), "{}", output.body);
        }
    }
}
