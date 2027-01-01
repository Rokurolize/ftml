/*
 * wasm/preproc.rs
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

use super::page_info::PageInfo;
use super::parsing::{ParseOutcome, convert_errors_utf16};
use super::prelude::*;
use super::settings::WikitextSettings;

#[wasm_bindgen]
pub fn preprocess(
    mut text: String,
    settings: Option<WikitextSettings>,
) -> Result<String, JsValue> {
    let admitted = match &settings {
        Some(settings) => crate::parsing::admit_units(text.len(), settings.get(), || {
            crate::preprocess_for_layout_with_html_blocks(
                &mut text,
                settings.get().layout,
                settings.get().enable_html_blocks,
            );
            crate::parsing::budget_check()
        }),
        None => crate::parsing::admit_units(
            text.len(),
            &crate::settings::WikitextSettings::from_mode(
                crate::settings::WikitextMode::Page,
                crate::layout::Layout::Wikijump,
            ),
            || {
                crate::preprocess(&mut text);
                crate::parsing::budget_check()
            },
        ),
    };
    admitted.map_err(exhaustion_error)?;
    Ok(text)
}

#[wasm_bindgen]
pub fn preprocess_and_parse(
    text: String,
    page_info: PageInfo,
    settings: WikitextSettings,
) -> Result<ParseOutcome, JsValue> {
    let (outcome, diagnostic_text) =
        crate::parsing::preprocess_and_parse_with_diagnostic_source(
            text,
            page_info.get(),
            settings.get(),
            &crate::render::SHARED_HANDLE,
        );
    let (tree, errors) = outcome.into();
    let errors = convert_errors_utf16(&diagnostic_text, errors);
    Ok(ParseOutcome::from_rust(tree, errors))
}

fn exhaustion_error(error: crate::work::Exhaustion) -> JsValue {
    JsValue::from_str(match error {
        crate::work::Exhaustion::InputTooLarge => "InputTooLarge",
        crate::work::Exhaustion::WorkBudgetExceeded => "WorkBudgetExceeded",
    })
}

#[cfg(all(test, target_arch = "wasm32"))]
mod tests {
    use super::prelude::*;
    use super::*;

    #[test]
    fn preprocess_and_parse_converts_diagnostics_against_preprocessed_text() {
        let dummy = serde_wasm_bindgen::to_value(&crate::data::PageInfo::dummy())
            .expect("serialize dummy page info");
        let page_info = PageInfo::new(dummy.unchecked_into()).expect("dummy page info");
        let settings =
            WikitextSettings::from_mode("page".to_owned(), "wikidot".to_owned())
                .expect("valid settings");
        let outcome =
            preprocess_and_parse("``木'' [[code]]".to_owned(), page_info, settings)
                .expect("valid outcome");
        let outcome = preprocess_and_parse(
            "[[iftags x]]a木[[/iftags]]abcdef[[code]]".to_owned(),
            page_info,
            settings,
        )
        .expect("valid outcome");
        assert!(outcome.errors().is_ok());
    }
}
