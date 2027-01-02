/*
 * wasm/settings.rs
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
use crate::layout::Layout as RustLayout;
use crate::settings::{
    WikitextMode as RustWikitextMode, WikitextSettings as RustWikitextSettings,
};
use std::str::FromStr;
use std::sync::Arc;

#[wasm_bindgen(typescript_custom_section)]
const TS_APPEND_CONTENT: &str = r#"
export interface IWikitextSettings {
    mode: WikitextMode;
    "max-parse-bytes"?: number;
    "max-work-units"?: number;
    max_parse_bytes?: number;
    max_work_units?: number;
    enable_page_syntax: boolean;
    use_true_ids: boolean;
    allow_local_paths: boolean;
}

export type WikitextMode =
    | 'page'
    | 'draft'
    | 'forum-post'
    | 'direct-message'
    | 'list'
"#;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(typescript_type = "IWikitextSettings")]
    pub type IWikitextSettings;
}

#[wasm_bindgen]
#[derive(Debug, Clone)]
pub struct WikitextSettings {
    pub(in crate::wasm) inner: Arc<RustWikitextSettings>,
}

#[wasm_bindgen]
impl WikitextSettings {
    #[inline]
    pub(crate) fn get(&self) -> &RustWikitextSettings {
        &self.inner
    }

    #[wasm_bindgen]
    pub fn copy(&self) -> WikitextSettings {
        WikitextSettings {
            inner: Arc::clone(&self.inner),
        }
    }

    #[wasm_bindgen(constructor)]
    pub fn new(settings: IWikitextSettings) -> Result<WikitextSettings, JsValue> {
        let settings: JsValue = settings.into();

        let settings: RustWikitextSettings = js_to_rust!(settings)?;
        if settings
            .max_work_units
            .is_some_and(|n| n > (1_u64 << 53) - 1)
        {
            return Err(JsValue::from_str(
                "max-work-units exceeds Number.MAX_SAFE_INTEGER",
            ));
        }
        Ok(WikitextSettings {
            inner: Arc::new(settings),
        })
    }

    #[wasm_bindgen]
    pub fn from_mode(mode: String, layout: String) -> Result<WikitextSettings, JsValue> {
        let rust_mode = RustWikitextMode::from_str(&mode)
            .map_err(|()| JsValue::from_str("Unknown mode"))?;

        let rust_layout = match layout.as_str() {
            "wikidot" => RustLayout::Wikidot,
            "wikijump" => RustLayout::Wikijump,
            _ => return Err(JsValue::from_str("Unknown layout")),
        };

        Ok(WikitextSettings {
            inner: Arc::new(RustWikitextSettings::from_mode(rust_mode, rust_layout)),
        })
    }
}
