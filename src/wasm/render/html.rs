/*
 * wasm/render/html.rs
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

use super::super::page_info::PageInfo;
use super::super::parsing::SyntaxTree;
use super::super::prelude::*;
use super::super::settings::WikitextSettings;
use crate::render::Render;
use crate::render::SnapshotRenderHandle;
use crate::render::html::{HtmlOutput as RustHtmlOutput, HtmlRender};
use std::sync::Arc;

#[wasm_bindgen(typescript_custom_section)]
const TS_APPEND_CONTENT: &str = r#"
export interface IHtmlOutput {
    body: string;
    style: string;
    meta: IHtmlMeta[];
}

export interface IHtmlMeta {
    tag_type: string;
    name: string;
    value: string;
}

export interface IBacklinks {
    included_pages: string[];
    internal_links: string[];
    external_links: string[];
}

export type IModuleRenderOutcome = { html: string } | "empty" | "unhandled";
export type IEmbedPolicyOutcome = { allowHtml: string } | "noMatch" | "suppress" | "default";
export type IFileSource =
    | { type: "url"; data: string }
    | { type: "file1"; data: { file: string } }
    | { type: "file2"; data: { page: string; file: string } }
    | { type: "file3"; data: { site: string; page: string; file: string } };
export interface IUserInfo {
    "user-id": number;
    "user-slug": string;
    "user-name": string;
    "user-karma": number;
    "user-avatar-data": string;
    "user-profile-url": string;
}
export interface IRenderSnapshot {
    modules?: Array<{ invocationId: number; outcome: IModuleRenderOutcome }>;
    pages?: Array<{ site: string; page: string; exists: boolean; title?: string | null }>;
    users?: Record<string, IUserInfo>;
    currentPageImages?: string[] | null;
    fileUrls?: Array<{ source: IFileSource; url: string }>;
    codeBlockLinkUrls?: Record<string, string>;
    htmlBlockUrls?: Record<string, string>;
    embedOutcomes?: Record<string, IEmbedPolicyOutcome>;
    embedVideoOutcomes?: Record<string, IEmbedPolicyOutcome>;
    embedCandidateOutcomes?: Record<string, IEmbedPolicyOutcome>;
    iframeOutcomes?: Record<string, IEmbedPolicyOutcome>;
    allowStandaloneEmbedSrcdoc?: boolean;
    galleryHtml?: Record<string, string>;
    socialHtml?: Record<string, string>;
    mailtoEnabled?: boolean;
    wikidotTabviewInitScript?: string | null;
}
"#;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(typescript_type = "string[]")]
    pub type IStyleArray;

    #[wasm_bindgen(typescript_type = "IHtmlMeta[]")]
    pub type IHtmlMetaArray;

    #[wasm_bindgen(typescript_type = "IBacklinks")]
    pub type IBacklinks;
}

#[wasm_bindgen]
#[derive(Debug, Clone)]
pub struct HtmlOutput {
    inner: Arc<RustHtmlOutput>,
}

#[wasm_bindgen]
impl HtmlOutput {
    #[wasm_bindgen]
    pub fn copy(&self) -> HtmlOutput {
        HtmlOutput {
            inner: Arc::clone(&self.inner),
        }
    }

    #[wasm_bindgen]
    pub fn body(&self) -> String {
        self.inner.body.clone()
    }

    #[wasm_bindgen]
    pub fn html_meta(&self) -> Result<IHtmlMetaArray, JsValue> {
        rust_to_js!(self.inner.meta).map(|meta| meta.into())
    }

    #[wasm_bindgen]
    pub fn styles(&self) -> Result<JsValue, JsValue> {
        rust_to_js!(self.inner.styles)
    }

    #[wasm_bindgen(js_name = resourceRequirements)]
    pub fn resource_requirements(&self) -> Result<JsValue, JsValue> {
        rust_to_js!(self.inner.resource_requirements)
    }

    #[wasm_bindgen]
    pub fn backlinks(&self) -> Result<IBacklinks, JsValue> {
        rust_to_js!(self.inner.backlinks).map(|backlinks| backlinks.into())
    }
}

#[wasm_bindgen]
pub fn render_html(
    syntax_tree: SyntaxTree,
    page_info: PageInfo,
    settings: WikitextSettings,
) -> HtmlOutput {
    let tree = syntax_tree.get();
    let page_info = page_info.get();
    let settings = settings.get();
    let html = HtmlRender.render(tree, page_info, settings);

    HtmlOutput {
        inner: Arc::new(html),
    }
}

#[wasm_bindgen]
pub fn render_html_with_snapshot(
    syntax_tree: SyntaxTree,
    page_info: PageInfo,
    settings: WikitextSettings,
    snapshot_json: String,
) -> Result<HtmlOutput, JsValue> {
    let snapshot: SnapshotRenderHandle =
        serde_json::from_str(&snapshot_json).map_err(super::super::error::error_to_js)?;
    let html = HtmlRender.render_with_handle(
        syntax_tree.get(),
        page_info.get(),
        settings.get(),
        &snapshot,
    );
    Ok(HtmlOutput {
        inner: Arc::new(html),
    })
}

#[cfg(test)]
#[path = "html/tests.rs"]
mod tests;
