/*
 * render/snapshot.rs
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

use super::{
    EmbedPolicyOutcome, IframeResource, ModuleInvocationId, ModuleRenderContext,
    ModuleRenderOutcome, ModuleRenderer, PageExistenceResolver, ResourcePolicyResolver,
    UserInfoResolver,
};
use crate::data::PageInfo;
use crate::data::UserInfo;
use crate::settings::WikitextSettings;
use crate::tree::{
    CodeBlock, Embed, EmbedCandidate, EmbedVideo, FileSource, Gallery, Module,
    SocialButtons,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::num::NonZeroUsize;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotPage {
    pub site: String,
    pub page: String,
    pub exists: bool,
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotModule {
    pub invocation_id: usize,
    pub outcome: ModuleRenderOutcome,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotFileUrl {
    pub source: FileSource<'static>,
    pub url: String,
}

/// Fully resolved caller data used by synchronous and WASM rendering.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RenderSnapshot {
    #[serde(default)]
    pub modules: Vec<SnapshotModule>,
    #[serde(default)]
    pub pages: Vec<SnapshotPage>,
    #[serde(default)]
    pub users: BTreeMap<String, UserInfo<'static>>,
    #[serde(default)]
    pub current_page_images: Option<Vec<String>>,
    #[serde(default)]
    pub file_urls: Vec<SnapshotFileUrl>,
    #[serde(default)]
    pub code_block_link_urls: BTreeMap<usize, String>,
    #[serde(default)]
    pub html_block_urls: BTreeMap<usize, String>,
    #[serde(default)]
    pub embed_outcomes: BTreeMap<String, EmbedPolicyOutcome>,
    #[serde(default)]
    pub embed_video_outcomes: BTreeMap<String, EmbedPolicyOutcome>,
    #[serde(default)]
    pub embed_candidate_outcomes: BTreeMap<String, EmbedPolicyOutcome>,
    #[serde(default)]
    pub iframe_outcomes: BTreeMap<String, EmbedPolicyOutcome>,
    #[serde(default = "default_allow_standalone_embed_srcdoc")]
    pub allow_standalone_embed_srcdoc: bool,
    #[serde(default)]
    pub gallery_html: BTreeMap<String, String>,
    #[serde(default)]
    pub social_html: BTreeMap<String, String>,
    #[serde(default = "default_mailto_enabled")]
    pub mailto_enabled: bool,
    #[serde(default)]
    pub wikidot_tabview_init_script: Option<String>,
}

impl Default for RenderSnapshot {
    fn default() -> Self {
        Self {
            modules: Vec::new(),
            pages: Vec::new(),
            users: BTreeMap::new(),
            current_page_images: None,
            file_urls: Vec::new(),
            code_block_link_urls: BTreeMap::new(),
            html_block_urls: BTreeMap::new(),
            embed_outcomes: BTreeMap::new(),
            embed_video_outcomes: BTreeMap::new(),
            embed_candidate_outcomes: BTreeMap::new(),
            iframe_outcomes: BTreeMap::new(),
            allow_standalone_embed_srcdoc: true,
            gallery_html: BTreeMap::new(),
            social_html: BTreeMap::new(),
            mailto_enabled: true,
            wikidot_tabview_init_script: None,
        }
    }
}

fn default_mailto_enabled() -> bool {
    true
}

fn default_allow_standalone_embed_srcdoc() -> bool {
    true
}

/// A zero-I/O `RenderHandle` backed only by serializable data.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
#[serde(transparent)]
pub struct SnapshotRenderHandle(pub RenderSnapshot);

impl SnapshotRenderHandle {
    /// Creates a render handle from its pre-resolved snapshot.
    pub fn new(snapshot: RenderSnapshot) -> Self {
        Self(snapshot)
    }

    /// Returns the pre-resolved snapshot.
    pub fn snapshot(&self) -> &RenderSnapshot {
        &self.0
    }
}

fn serialized_key<T: Serialize>(value: &T) -> Option<String> {
    serde_json::to_string(value).ok()
}

impl PageExistenceResolver for SnapshotRenderHandle {
    fn current_page_images(&self) -> Option<&[String]> {
        self.0.current_page_images.as_deref()
    }

    fn page_exists(&self, site: &str, page: &str) -> bool {
        self.0
            .pages
            .iter()
            .find(|entry| entry.site == site && entry.page == page)
            .is_some_and(|entry| entry.exists)
    }

    fn page_title(&self, site: &str, page: &str) -> Option<String> {
        self.0
            .pages
            .iter()
            .find(|entry| entry.site == site && entry.page == page)
            .and_then(|entry| entry.title.clone())
    }
}

impl UserInfoResolver for SnapshotRenderHandle {
    fn user_info(&self, name: &str) -> Option<UserInfo<'static>> {
        self.0.users.get(name).cloned()
    }
}

impl ModuleRenderer for SnapshotRenderHandle {
    fn render_module(
        &self,
        _module: &Module<'_>,
        ctx: &mut ModuleRenderContext<'_>,
    ) -> ModuleRenderOutcome {
        self.0
            .modules
            .iter()
            .find(|entry| entry.invocation_id == ctx.invocation_id().0)
            .map_or(ModuleRenderOutcome::Unhandled, |entry| {
                entry.outcome.clone()
            })
    }
}

impl ResourcePolicyResolver for SnapshotRenderHandle {
    fn file_url(
        &self,
        source: &FileSource<'_>,
        _info: &PageInfo<'_>,
        _settings: &WikitextSettings,
    ) -> Option<String> {
        self.0
            .file_urls
            .iter()
            .find(|entry| &entry.source == source)
            .map(|entry| entry.url.clone())
    }

    fn code_block_link_url(
        &self,
        _block: &CodeBlock<'_>,
        index: NonZeroUsize,
        _info: &PageInfo<'_>,
    ) -> Option<String> {
        self.0.code_block_link_urls.get(&index.get()).cloned()
    }

    fn html_block_url(
        &self,
        index: usize,
        _html: &str,
        _info: &PageInfo<'_>,
    ) -> Option<String> {
        self.0.html_block_urls.get(&index).cloned()
    }

    fn resolve_embed(
        &self,
        embed: &Embed<'_>,
        _info: &PageInfo<'_>,
        _settings: &WikitextSettings,
    ) -> EmbedPolicyOutcome {
        serialized_key(embed)
            .and_then(|key| self.0.embed_outcomes.get(&key).cloned())
            .unwrap_or(EmbedPolicyOutcome::Default)
    }

    fn resolve_embed_video(
        &self,
        video: &EmbedVideo<'_>,
        _info: &PageInfo<'_>,
        _settings: &WikitextSettings,
    ) -> EmbedPolicyOutcome {
        serialized_key(video)
            .and_then(|key| self.0.embed_video_outcomes.get(&key).cloned())
            .unwrap_or(EmbedPolicyOutcome::Default)
    }

    fn resolve_embed_candidate(
        &self,
        candidate: &EmbedCandidate<'_>,
        _info: &PageInfo<'_>,
        _settings: &WikitextSettings,
    ) -> EmbedPolicyOutcome {
        serialized_key(candidate)
            .and_then(|key| self.0.embed_candidate_outcomes.get(&key).cloned())
            .unwrap_or(EmbedPolicyOutcome::Default)
    }

    fn resolve_iframe(
        &self,
        iframe: IframeResource<'_>,
        _info: &PageInfo<'_>,
        _settings: &WikitextSettings,
    ) -> EmbedPolicyOutcome {
        serialized_key(&(iframe.url, iframe.source, iframe.attributes))
            .and_then(|key| self.0.iframe_outcomes.get(&key).cloned())
            .unwrap_or(EmbedPolicyOutcome::Default)
    }

    fn allow_standalone_embed_srcdoc(&self) -> bool {
        self.0.allow_standalone_embed_srcdoc
    }

    fn render_gallery(
        &self,
        gallery: &Gallery<'_>,
        _info: &PageInfo<'_>,
        _settings: &WikitextSettings,
    ) -> Option<String> {
        serialized_key(gallery).and_then(|key| self.0.gallery_html.get(&key).cloned())
    }

    fn render_social(
        &self,
        social: &SocialButtons,
        _info: &PageInfo<'_>,
        _settings: &WikitextSettings,
    ) -> Option<String> {
        serialized_key(social).and_then(|key| self.0.social_html.get(&key).cloned())
    }

    fn mailto_enabled(&self) -> bool {
        self.0.mailto_enabled
    }

    fn wikidot_tabview_init_script(&self) -> Option<&str> {
        self.0.wikidot_tabview_init_script.as_deref()
    }
}

impl From<Vec<(ModuleInvocationId, ModuleRenderOutcome)>> for RenderSnapshot {
    fn from(modules: Vec<(ModuleInvocationId, ModuleRenderOutcome)>) -> Self {
        Self {
            modules: modules
                .into_iter()
                .map(|(invocation_id, outcome)| SnapshotModule {
                    invocation_id: invocation_id.0,
                    outcome,
                })
                .collect(),
            ..Self::default()
        }
    }
}

#[cfg(test)]
#[path = "snapshot/tests.rs"]
mod tests;
