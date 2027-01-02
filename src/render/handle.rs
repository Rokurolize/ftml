/*
 * render/handle.rs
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

use crate::data::{Backlinks, KarmaLevel, PageInfo, UserInfo};
use crate::layout::Layout;
#[cfg(feature = "html")]
use crate::render::html::{HtmlMeta, HtmlResourceRequirement};
use crate::render::messages;
#[cfg(feature = "html")]
use crate::render::resource::{
    AttachmentPolicyOutcome, HtmlBlockOutput, HtmlBlockResource, IframeResource,
    ResolvedGalleryItem, ResourceUrl, SocialRenderContext, UrlPolicyOutcome,
};
use crate::settings::WikitextSettings;
#[cfg(feature = "html")]
use crate::tree::EmbedCandidate;
use crate::tree::{
    CodeBlock, Embed, EmbedVideo, FileSource, Gallery, HostFragment, ImageSize,
    LinkLabel, LinkLocation, Module, SocialButtons,
};
#[cfg(any(feature = "html", test))]
use crate::url::BuildSiteUrl;
use sha1::{Digest, Sha1};
use sha2::Sha256;
use std::borrow::Cow;
use std::fmt;
use std::num::NonZeroUsize;
use unicode_normalization::UnicodeNormalization;

fn hex_lower(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(hex, "{byte:02x}").expect("writing to a string cannot fail");
    }
    hex
}

#[derive(Debug)]
pub struct Handle;

pub(crate) static SHARED_HANDLE: Handle = Handle;

#[derive(Copy, Clone)]
pub(crate) struct UserInfoResolverRef<'r> {
    resolver: &'r dyn UserInfoResolver,
}

impl<'r> UserInfoResolverRef<'r> {
    pub(crate) fn new(resolver: &'r dyn UserInfoResolver) -> Self {
        Self { resolver }
    }

    pub(crate) fn get(self) -> &'r dyn UserInfoResolver {
        self.resolver
    }
}

impl fmt::Debug for UserInfoResolverRef<'_> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("UserInfoResolverRef")
            .finish_non_exhaustive()
    }
}

/// Deterministic per-render occurrence index of an `Element::Module` in document traversal order.
#[derive(
    Serialize, Deserialize, Debug, Copy, Clone, Hash, PartialEq, Eq, PartialOrd, Ord,
)]
#[serde(transparent)]
pub struct ModuleInvocationId(pub usize);

/// Controlled synchronous context exposed to `ModuleRenderer::render_module`.
#[derive(Debug)]
pub struct ModuleRenderContext<'a> {
    invocation_id: ModuleInvocationId,
    page_info: &'a PageInfo<'a>,
    settings: &'a WikitextSettings,
    styles: &'a mut Vec<String>,
    #[cfg(feature = "html")]
    meta: &'a mut Vec<HtmlMeta>,
    backlinks: &'a mut Backlinks<'static>,
    #[cfg(feature = "html")]
    resource_requirements: &'a mut Vec<HtmlResourceRequirement>,
    inside_footnote: bool,
    inside_bibliography: bool,
}

impl<'a> ModuleRenderContext<'a> {
    #[cfg(feature = "html")]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        invocation_id: ModuleInvocationId,
        page_info: &'a PageInfo<'a>,
        settings: &'a WikitextSettings,
        styles: &'a mut Vec<String>,
        meta: &'a mut Vec<HtmlMeta>,
        backlinks: &'a mut Backlinks<'static>,
        resource_requirements: &'a mut Vec<HtmlResourceRequirement>,
        inside_footnote: bool,
        inside_bibliography: bool,
    ) -> Self {
        Self {
            invocation_id,
            page_info,
            settings,
            styles,
            meta,
            backlinks,
            resource_requirements,
            inside_footnote,
            inside_bibliography,
        }
    }

    pub fn invocation_id(&self) -> ModuleInvocationId {
        self.invocation_id
    }

    pub fn page_info(&self) -> &PageInfo<'_> {
        self.page_info
    }

    pub fn settings(&self) -> &WikitextSettings {
        self.settings
    }

    pub fn layout(&self) -> Layout {
        self.settings.layout
    }

    pub fn inside_footnote(&self) -> bool {
        self.inside_footnote
    }

    pub fn inside_bibliography(&self) -> bool {
        self.inside_bibliography
    }

    /// Appends a stylesheet at the module's exact document cascade position.
    pub fn push_style(&mut self, css: String) {
        self.styles.push(css);
    }

    #[cfg(feature = "html")]
    pub fn push_meta(&mut self, meta: HtmlMeta) {
        self.meta.push(meta);
    }

    pub fn extend_backlinks(&mut self, other: &Backlinks<'_>) {
        self.backlinks
            .included_pages
            .extend(other.included_pages.iter().cloned());
        self.backlinks
            .internal_links
            .extend(other.internal_links.iter().cloned());
        self.backlinks.external_links.extend(
            other
                .external_links
                .iter()
                .map(|link| Cow::Owned(link.to_string())),
        );
    }

    #[cfg(feature = "html")]
    pub fn require_resource(&mut self, req: HtmlResourceRequirement) {
        self.resource_requirements.push(req);
    }
}

/// Result returned by a host `ModuleRenderer` for one `Element::Module` node.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ModuleRenderOutcome {
    /// Emit trusted host-produced HTML at the module's exact AST position.
    Html(String),
    /// Emit no visible body HTML.
    Empty,
    /// Defer to FTML's built-in fallback.
    Unhandled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostFragmentOutcome {
    /// Emits trusted host HTML before any parsed child elements.
    Html(String),
    /// Emits trusted opening and closing HTML around parsed child elements.
    Wrap { open: String, close: String },
    /// Emits no host HTML and leaves parsed child elements in place.
    Empty,
    /// Leaves the source literal visible and renders parsed child elements.
    Unhandled,
}

/// Synchronous host renderer for `Element::Module` nodes.
pub trait ModuleRenderer: Send + Sync {
    fn render_module(
        &self,
        module: &Module<'_>,
        ctx: &mut ModuleRenderContext<'_>,
    ) -> ModuleRenderOutcome {
        let _ = (module, ctx);
        ModuleRenderOutcome::Unhandled
    }

    /// Renders only trusted fragments inserted through `HostFragment`.
    fn render_host_fragment(
        &self,
        fragment: &HostFragment<'_>,
        ctx: &mut ModuleRenderContext<'_>,
    ) -> HostFragmentOutcome {
        let _ = (fragment, ctx);
        HostFragmentOutcome::Unhandled
    }
}

/// Policy disposition returned by `ResourcePolicyResolver::resolve_embed` and `resolve_embed_video`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum EmbedPolicyOutcome {
    /// Emit this allowlisted or rewritten HTML verbatim.
    AllowHtml(String),
    /// Emit Wikidot's standard no-match error block.
    NoMatch,
    /// Suppress output completely.
    Suppress,
    /// Fall back to FTML's default layout rendering.
    Default,
}

/// Synchronous host policy and snapshot resolver for files, hosted code links, embeds, galleries, social buttons, mailto policy, and tabview scripts.
pub trait ResourcePolicyResolver: Send + Sync {
    #[cfg(feature = "html")]
    fn resolve_url(
        &self,
        request: ResourceUrl<'_>,
        info: &PageInfo<'_>,
        settings: &WikitextSettings,
    ) -> UrlPolicyOutcome {
        let source = match request {
            ResourceUrl::FileLink(file) => FileSource::parse(file),
            ResourceUrl::Image(source) => Some(source.clone()),
            ResourceUrl::Link {
                location: LinkLocation::Url(url),
                ..
            } if url.starts_with("/local--files/") => {
                Some(FileSource::Url(Cow::Borrowed(url)))
            }
            _ => None,
        };
        source
            .and_then(|source| self.file_url(&source, info, settings))
            .into()
    }

    #[cfg(feature = "html")]
    fn resolve_attachment_image(
        &self,
        _request: ResourceUrl<'_>,
        _info: &PageInfo<'_>,
        _settings: &WikitextSettings,
    ) -> AttachmentPolicyOutcome {
        AttachmentPolicyOutcome::Default
    }

    #[cfg(feature = "html")]
    fn resolve_code_block_link(
        &self,
        block: &CodeBlock<'_>,
        index: NonZeroUsize,
        info: &PageInfo<'_>,
    ) -> UrlPolicyOutcome {
        self.code_block_link_url(block, index, info).into()
    }

    #[cfg(feature = "html")]
    fn resolve_html_block(
        &self,
        block: HtmlBlockResource<'_>,
        info: &PageInfo<'_>,
        _settings: &WikitextSettings,
    ) -> HtmlBlockOutput {
        block
            .index
            .and_then(|index| self.html_block_url(index.get(), block.contents, info))
            .map_or(HtmlBlockOutput::Default, HtmlBlockOutput::Hosted)
    }

    #[cfg(feature = "html")]
    fn resolve_iframe(
        &self,
        _iframe: IframeResource<'_>,
        _info: &PageInfo<'_>,
        _settings: &WikitextSettings,
    ) -> EmbedPolicyOutcome {
        EmbedPolicyOutcome::Default
    }

    #[cfg(feature = "html")]
    fn resolve_embed_candidate(
        &self,
        _candidate: &EmbedCandidate<'_>,
        _info: &PageInfo<'_>,
        _settings: &WikitextSettings,
    ) -> EmbedPolicyOutcome {
        EmbedPolicyOutcome::Default
    }

    /// Explicitly opts into Wikidot's standalone handling of authored embed `srcdoc` on `Default`.
    #[cfg(feature = "html")]
    fn allow_standalone_embed_srcdoc(&self) -> bool {
        false
    }

    /// Returns authorized gallery items in display order. An empty vector is an explicit empty result.
    #[cfg(feature = "html")]
    fn resolve_gallery(
        &self,
        _gallery: &Gallery<'_>,
        _info: &PageInfo<'_>,
        _settings: &WikitextSettings,
    ) -> Option<Vec<ResolvedGalleryItem>> {
        None
    }

    #[cfg(feature = "html")]
    fn render_social_with_context(
        &self,
        social: &SocialButtons,
        _context: SocialRenderContext<'_>,
        info: &PageInfo<'_>,
        settings: &WikitextSettings,
    ) -> Option<String> {
        self.render_social(social, info, settings)
    }

    fn file_url(
        &self,
        _source: &FileSource<'_>,
        _info: &PageInfo<'_>,
        _settings: &WikitextSettings,
    ) -> Option<String> {
        None
    }

    fn code_block_link_url(
        &self,
        _block: &CodeBlock<'_>,
        _index: NonZeroUsize,
        _info: &PageInfo<'_>,
    ) -> Option<String> {
        None
    }

    fn html_block_url(
        &self,
        _index: usize,
        _html: &str,
        _info: &PageInfo<'_>,
    ) -> Option<String> {
        None
    }

    fn resolve_embed(
        &self,
        _embed: &Embed<'_>,
        _info: &PageInfo<'_>,
        _settings: &WikitextSettings,
    ) -> EmbedPolicyOutcome {
        EmbedPolicyOutcome::Default
    }

    fn resolve_embed_video(
        &self,
        _video: &EmbedVideo<'_>,
        _info: &PageInfo<'_>,
        _settings: &WikitextSettings,
    ) -> EmbedPolicyOutcome {
        EmbedPolicyOutcome::Default
    }

    fn render_gallery(
        &self,
        _gallery: &Gallery<'_>,
        _info: &PageInfo<'_>,
        _settings: &WikitextSettings,
    ) -> Option<String> {
        None
    }

    fn render_social(
        &self,
        _social: &SocialButtons,
        _info: &PageInfo<'_>,
        _settings: &WikitextSettings,
    ) -> Option<String> {
        None
    }

    fn mailto_enabled(&self) -> bool {
        true
    }

    fn wikidot_tabview_init_script(&self) -> Option<&str> {
        None
    }
}

/// Unified synchronous handle consumed by `HtmlRender::render_with_handle`.
pub trait RenderHandle:
    PageExistenceResolver
    + UserInfoResolver
    + ModuleRenderer
    + ResourcePolicyResolver
    + Send
    + Sync
{
}

impl<T> RenderHandle for T where
    T: PageExistenceResolver
        + UserInfoResolver
        + ModuleRenderer
        + ResourcePolicyResolver
        + Send
        + Sync
{
}

#[cfg(feature = "html")]
#[derive(Copy, Clone)]
pub(crate) struct RenderHandleRef<'h> {
    handle: &'h dyn RenderHandle,
}

#[cfg(feature = "html")]
impl<'h> RenderHandleRef<'h> {
    pub(crate) fn new(handle: &'h dyn RenderHandle) -> Self {
        Self { handle }
    }

    pub(crate) fn get(self) -> &'h dyn RenderHandle {
        self.handle
    }
}

#[cfg(feature = "html")]
impl fmt::Debug for RenderHandleRef<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RenderHandleRef").finish_non_exhaustive()
    }
}

#[cfg(feature = "html")]
#[derive(Copy, Clone)]
pub(crate) struct LegacyResolverHandle<'r> {
    page_existence: &'r dyn PageExistenceResolver,
    user_info: &'r dyn UserInfoResolver,
}

#[cfg(feature = "html")]
impl<'r> LegacyResolverHandle<'r> {
    pub(crate) fn new(
        page_existence: &'r dyn PageExistenceResolver,
        user_info: &'r dyn UserInfoResolver,
    ) -> Self {
        Self {
            page_existence,
            user_info,
        }
    }
}

#[cfg(feature = "html")]
impl fmt::Debug for LegacyResolverHandle<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LegacyResolverHandle")
            .finish_non_exhaustive()
    }
}

#[cfg(feature = "html")]
impl PageExistenceResolver for LegacyResolverHandle<'_> {
    fn current_page_images(&self) -> Option<&[String]> {
        self.page_existence.current_page_images()
    }

    fn page_exists(&self, site: &str, page: &str) -> bool {
        self.page_existence.page_exists(site, page)
    }

    fn page_title(&self, site: &str, page: &str) -> Option<String> {
        self.page_existence.page_title(site, page)
    }
}

#[cfg(feature = "html")]
impl UserInfoResolver for LegacyResolverHandle<'_> {
    fn user_info(&self, name: &str) -> Option<UserInfo<'static>> {
        self.user_info.user_info(name)
    }
}

#[cfg(feature = "html")]
impl ModuleRenderer for LegacyResolverHandle<'_> {}

#[cfg(feature = "html")]
impl ResourcePolicyResolver for LegacyResolverHandle<'_> {
    fn allow_standalone_embed_srcdoc(&self) -> bool {
        true
    }
}

/// Resolves whether an internal page reference names an existing page.
///
/// FTML performs this lookup synchronously while rendering. Callers backed by
/// an asynchronous data store should resolve all references in the syntax tree
/// in advance and provide a resolver over that snapshot.
pub trait PageExistenceResolver: Send + Sync {
    /// Ordered image filenames for the rendered page, if supplied by the caller.
    fn current_page_images(&self) -> Option<&[String]> {
        None
    }

    fn page_exists(&self, site: &str, page: &str) -> bool;

    /// The display title of an existing page, used for
    /// [`LinkLabel::Title`](crate::tree::LinkLabel::Title) labels.
    fn page_title(&self, _site: &str, _page: &str) -> Option<String> {
        None
    }
}

/// Resolves a parsed user name to its canonical account information.
///
/// Callers backed by an asynchronous data store should resolve all user names
/// in the syntax tree in advance and provide a resolver over that snapshot.
pub trait UserInfoResolver: Send + Sync {
    fn user_info(&self, name: &str) -> Option<UserInfo<'static>>;
}

impl PageExistenceResolver for Handle {
    fn page_exists(&self, site: &str, page: &str) -> bool {
        self.get_page_exists(site, page)
    }
}

impl UserInfoResolver for Handle {
    fn user_info(&self, name: &str) -> Option<UserInfo<'static>> {
        self.get_user_info(name)
    }
}

impl ModuleRenderer for Handle {}

impl ResourcePolicyResolver for Handle {
    #[cfg(feature = "html")]
    fn allow_standalone_embed_srcdoc(&self) -> bool {
        true
    }
}

pub fn wikidot_user_slug(name: &str) -> String {
    let mut slug = String::with_capacity(name.len());
    let mut pending_separator = false;
    let mut leading_underscore = false;
    let mut seen_character = false;

    for character in name.nfkd() {
        if is_user_slug_combining_mark(character) {
            continue;
        }

        if !seen_character {
            seen_character = true;
            leading_underscore = character == '_';
        }

        if character.is_ascii_alphanumeric() {
            if pending_separator && !slug.is_empty() {
                slug.push('-');
            }

            pending_separator = false;
            slug.push(character.to_ascii_lowercase());
        } else {
            pending_separator = true;
        }
    }

    if slug.is_empty() && leading_underscore {
        slug.push('_');
    }

    slug
}

fn is_user_slug_combining_mark(character: char) -> bool {
    matches!(
        character,
        '\u{300}'..='\u{36f}'
            | '\u{483}'..='\u{489}'
            | '\u{1ab0}'..='\u{1aff}'
            | '\u{1dc0}'..='\u{1dff}'
            | '\u{20d0}'..='\u{20ff}'
            | '\u{fe20}'..='\u{fe2f}'
    )
}

impl Handle {
    pub fn render_module(&self, buffer: &mut String, module: &Module) {
        match module {
            Module::Runtime { name, .. } => {
                debug!("Rendering runtime module '{name}'");
                str_write!(buffer, "<p>TODO: module {name}</p>");
            }
            _ => {
                debug!("Rendering module '{}'", module.name());
                str_write!(buffer, "<p>TODO: module {}</p>", module.name());
            }
        }
    }

    pub fn get_page_title(&self, _site: &str, _page: &str) -> Option<String> {
        debug!("Fetching page title");

        #[cfg(test)]
        if _page == "missing" {
            return None;
        }

        Some(format!("TODO: actual title ({_site} {_page})"))
    }

    pub fn get_page_exists(&self, _site: &str, _page: &str) -> bool {
        debug!("Checking page existence");

        !(cfg!(test) && _page == "missing")
    }

    pub fn get_user_info(&self, name: &str) -> Option<UserInfo<'static>> {
        debug!("Fetching user info (name '{name}')");

        if cfg!(test) && name == "missing" {
            return None;
        }

        let slug = wikidot_user_slug(name);
        if slug.is_empty() {
            return None;
        }

        let mut info = UserInfo::fallback();
        info.user_name = Cow::Owned(slug.clone());
        info.user_profile_url = Cow::Owned(format!("/user:info/{slug}"));
        Some(info)
    }

    pub fn get_file_link<'a>(
        &self,
        source: &FileSource<'a>,
        info: &PageInfo,
        settings: &WikitextSettings,
    ) -> Option<Cow<'a, str>> {
        let (site, page, file): (&str, &str, &str) = match source {
            FileSource::Url(url)
                if url.starts_with("/local--files/") && !settings.allow_local_paths =>
            {
                warn!(
                    "Specified canonical local file source when local paths are disabled"
                );
                return None;
            }
            FileSource::Url(url) => return Some(Cow::clone(url)),
            FileSource::File1 { .. }
            | FileSource::File2 { .. }
            | FileSource::File3 { .. }
                if !settings.allow_local_paths =>
            {
                warn!("Specified path file source when local paths are disabled");
                return None;
            }
            FileSource::File1 { file }
                if settings.layout.legacy() && file.starts_with('/') =>
            {
                return Some(Cow::Owned(format!(
                    "/local--files/{}",
                    file.trim_start_matches('/'),
                )));
            }
            FileSource::File1 { file } if settings.layout.legacy() => {
                let page = match info.category.as_deref() {
                    Some(category) if category != "_default" => {
                        format!("{category}:{}", info.page)
                    }
                    _ => info.page.to_string(),
                };
                return Some(Cow::Owned(format!("/local--files/{page}/{file}")));
            }
            FileSource::File2 { page, file } if settings.layout.legacy() => {
                return Some(Cow::Owned(format!("/local--files/{page}/{file}")));
            }
            FileSource::File3 { site, page, file } if settings.layout.legacy() => {
                return Some(Cow::Owned(format!("/local--files/{site}/{page}/{file}")));
            }
            FileSource::File1 { file } => (&info.site, &info.page, file),
            FileSource::File2 { page, file } => (&info.site, page, file),
            FileSource::File3 { site, page, file } => (site, page, file),
        };

        Some(Cow::Owned(format!(
            "https://{site}.wjfiles.com/local--files/{page}/{file}",
        )))
    }

    pub fn get_local_file_path_link<'a>(
        &self,
        path: &'a str,
        info: &PageInfo,
        settings: &WikitextSettings,
    ) -> Option<Cow<'a, str>> {
        if !settings.allow_local_paths {
            warn!("Specified path file source when local paths are disabled");
            return None;
        }

        if settings.layout.legacy() {
            return Some(Cow::Owned(format!("/local--files/{path}")));
        }

        Some(Cow::Owned(format!(
            "https://{}.wjfiles.com/local--files/{path}",
            info.site,
        )))
    }

    /// Resolves the display and original-file URLs for an attachment image.
    ///
    /// The parser retains the attachment filename. This handle materializes
    /// the URLs without asserting that the file exists or is authorized.
    pub fn get_implicit_attachment_image_links(
        &self,
        file: &str,
        page: Option<&str>,
        size: ImageSize,
        info: &PageInfo,
        settings: &WikitextSettings,
    ) -> Option<(String, String)> {
        if !settings.layout.legacy() {
            warn!("Specified a Wikidot attachment image in a non-legacy layout");
            return None;
        }
        if !settings.allow_local_paths {
            warn!("Specified an attachment image when local paths are disabled");
            return None;
        }

        let page = match page {
            Some(page) => page.to_owned(),
            None => match info.category.as_deref() {
                Some(category) if category != "_default" => {
                    format!("{category}:{}", info.page)
                }
                _ => info.page.to_string(),
            },
        };
        let file = file.replace('\\', "/");
        let source_owns_path = page.is_empty()
            && (file.starts_with("data:")
                || matches!(file.as_bytes().first(), Some(b'\'' | b'"'))
                    && file.contains('/'));
        let original = if source_owns_path {
            format!("/local--files/{file}")
        } else {
            format!("/local--files/{page}/{file}")
        };
        let display = if source_owns_path {
            format!("/local--resized-images/{file}/{}", size.file_name())
        } else {
            format!("/local--resized-images/{page}/{file}/{}", size.file_name())
        };
        Some((display, original))
    }

    pub fn get_link_label<F>(
        &self,
        site: &str,
        link: &LinkLocation,
        label: &LinkLabel,
        f: F,
    ) where
        F: FnOnce(&str),
    {
        let page_title;
        let label_text = match label {
            LinkLabel::Text(text)
            | LinkLabel::TextPreservingNul(text)
            | LinkLabel::Slug(text)
            | LinkLabel::Title(text) => text,
            LinkLabel::Url => match link {
                LinkLocation::Url(url) => url.as_ref(),
                LinkLocation::Page(page_ref) => {
                    warn!("Link label requested raw URL text for page link");
                    page_title = page_ref.to_string();
                    &page_title
                }
            },
            LinkLabel::Page => match link {
                LinkLocation::Page(page_ref) => {
                    let (site, page, _) = page_ref.fields_or(site);
                    page_title = match self.get_page_title(site, page) {
                        Some(title) => title,
                        None => page_ref.to_string(),
                    };

                    &page_title
                }
                LinkLocation::Url(url) => {
                    warn!("Link label requested page title for URL link");
                    url.as_ref()
                }
            },
        };

        f(label_text);
    }

    pub fn get_karma_style(&self, karma: KarmaLevel) -> &'static str {
        match karma {
            KarmaLevel::Zero => {
                "background-image: url(https://www.wikidot.com/userkarma.php?u=8976177)"
            }
            KarmaLevel::One => {
                "background-image: url(https://www.wikidot.com/userkarma.php?u=172570)"
            }
            KarmaLevel::Two => {
                "background-image: url(https://www.wikidot.com/userkarma.php?u=172952)"
            }
            KarmaLevel::Three => {
                "background-image: url(https://www.wikidot.com/userkarma.php?u=172904)"
            }
            KarmaLevel::Four => {
                "background-image: url(https://www.wikidot.com/userkarma.php?u=6040770)"
            }
            KarmaLevel::Five => {
                "background-image: url(https://www.wikidot.com/userkarma.php?u=4598089)"
            }
        }
    }

    pub fn get_message(&self, language: &str, message: &str) -> &'static str {
        debug!("Fetching message (language {language}, key {message})");

        messages::get(language, message).unwrap_or_else(|| {
            error!("Unknown message requested (key {message})");
            "?"
        })
    }

    pub fn post_html(&self, info: &PageInfo, html: &str) -> String {
        self.post_html_bytes(info, html.as_bytes())
    }

    #[cfg(any(feature = "html", test))]
    pub(crate) fn post_html_wikidot(
        &self,
        info: &PageInfo,
        html: &str,
        placeholder_offsets: &[usize],
    ) -> String {
        if placeholder_offsets.is_empty() {
            return self.post_html(info, html);
        }
        let mut bytes = Vec::with_capacity(html.len());
        let source = html.as_bytes();
        let mut cursor = 0;
        for &offset in placeholder_offsets {
            if offset < cursor || offset >= source.len() {
                continue;
            }
            bytes.extend_from_slice(&source[cursor..offset]);
            bytes.push(0xff);
            cursor = offset + '\u{fffd}'.len_utf8();
        }
        bytes.extend_from_slice(&source[cursor..]);
        self.post_html_bytes(info, &bytes)
    }

    fn post_html_bytes(&self, info: &PageInfo, html: &[u8]) -> String {
        debug!("Submitting HTML to create iframe-able snippet");

        // snapshot-108 (ftml-batch-verify-20261207-085913-a1a102d6 rev 0):
        // live embeds `/<page-fullname>/html/<sha1>-<token>`.
        let page: Cow<'_, str> = match info.category.as_deref() {
            Some(category) if !category.is_empty() && category != "_default" => {
                Cow::Owned(format!("{category}:{}", info.page))
            }
            _ => Cow::Borrowed(info.page.as_ref()),
        };
        let sha256 = Sha256::digest(html);
        let token_hex = hex_lower(&sha256);
        let token = u64::from_str_radix(&token_hex[..15], 16)
            .expect("15 hex digits fit in a u64");
        let digest = hex_lower(&Sha1::digest(html));

        format!("/{page}/html/{digest}-{token}")
    }

    pub fn post_code(&self, index: NonZeroUsize, code: &str) -> String {
        debug!("Submitting code snippet (index {})", index.get());

        let _ = code;

        format!("/code/{index}")
    }
}

#[cfg(any(feature = "html", test))]
impl BuildSiteUrl for Handle {
    fn build_url(&self, site: &str, path: &str, extra: Option<&str>) -> String {
        let extra = extra.unwrap_or("");
        format!("https://{site}.wikijump.com/{path}{extra}")
    }
}

#[test]
fn handle_fallbacks_cover_rendering_helpers() {
    use crate::layout::Layout;
    use crate::settings::WikitextMode;

    let handle = Handle;
    let info = PageInfo::dummy();
    let mut settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);

    let mut module_output = String::new();
    let module = Module::rate();
    handle.render_module(&mut module_output, &module);
    assert_eq!(
        module_output,
        format!("<p>TODO: module {}</p>", module.name()),
    );

    assert_eq!(
        handle.get_page_title("sandbox", "page"),
        Some(str!("TODO: actual title (sandbox page)")),
    );
    assert!(handle.get_page_exists("sandbox", "page"));
    assert!(!handle.get_page_exists("sandbox", "missing"));

    let user = handle.get_user_info("ExampleUser").unwrap();
    assert_eq!(user.user_name, "exampleuser");
    assert_eq!(user.user_profile_url, "/user:info/exampleuser");
    assert!(handle.get_user_info("missing").is_none());
    assert_eq!(
        handle.get_user_info("_").unwrap().user_profile_url,
        "/user:info/_",
    );

    let paren_user = handle.get_user_info("syutaro)").unwrap();
    assert_eq!(paren_user.user_name, "syutaro");
    assert_eq!(paren_user.user_profile_url, "/user:info/syutaro");

    let rlm_user = handle.get_user_info("den_wgC73NFT9I\u{200f}").unwrap();
    assert_eq!(rlm_user.user_name, "den-wgc73nft9i");
    assert_eq!(rlm_user.user_profile_url, "/user:info/den-wgc73nft9i");

    let double_dash = handle.get_user_info("dino--draws").unwrap();
    assert_eq!(double_dash.user_name, "dino-draws");
    assert_eq!(double_dash.user_profile_url, "/user:info/dino-draws");

    let trailing_dash = handle.get_user_info("shirasutaro-").unwrap();
    assert_eq!(trailing_dash.user_name, "shirasutaro");
    assert_eq!(trailing_dash.user_profile_url, "/user:info/shirasutaro");

    assert!(handle.get_user_info("日本語ユーザー").is_none());
    assert!(handle.get_user_info("テスト_太郎").is_none());
    assert!(handle.get_user_info("---").is_none());
    assert!(handle.get_user_info("!@#").is_none());
    assert!(handle.get_user_info("   ").is_none());

    assert_eq!(
        handle
            .get_file_link(
                &FileSource::Url(cow!("https://example.com/file.png")),
                &info,
                &settings,
            )
            .as_deref(),
        Some("https://example.com/file.png"),
    );
    assert_eq!(
        handle
            .get_file_link(
                &FileSource::File1 {
                    file: cow!("local.png"),
                },
                &info,
                &settings,
            )
            .as_deref(),
        Some("https://sandbox.wjfiles.com/local--files/some-page/local.png"),
    );
    assert_eq!(
        handle
            .get_file_link(
                &FileSource::File2 {
                    page: cow!("other-page"),
                    file: cow!("other.png"),
                },
                &info,
                &settings,
            )
            .as_deref(),
        Some("https://sandbox.wjfiles.com/local--files/other-page/other.png"),
    );
    assert_eq!(
        handle
            .get_file_link(
                &FileSource::File3 {
                    site: cow!("other-site"),
                    page: cow!("third-page"),
                    file: cow!("third.png"),
                },
                &info,
                &settings,
            )
            .as_deref(),
        Some("https://other-site.wjfiles.com/local--files/third-page/third.png"),
    );

    let mut legacy_info = PageInfo::dummy();
    legacy_info.category = Some(cow!("run-owned"));
    let legacy_settings =
        WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    assert_eq!(
        handle
            .get_file_link(
                &FileSource::File1 {
                    file: cow!("local.png"),
                },
                &legacy_info,
                &legacy_settings,
            )
            .as_deref(),
        Some("/local--files/run-owned:some-page/local.png"),
    );
    assert_eq!(
        handle
            .get_file_link(
                &FileSource::File2 {
                    page: cow!("other-page"),
                    file: cow!("other.png"),
                },
                &legacy_info,
                &legacy_settings,
            )
            .as_deref(),
        Some("/local--files/other-page/other.png"),
    );
    assert_eq!(
        handle
            .get_file_link(
                &FileSource::File3 {
                    site: cow!("other-site"),
                    page: cow!("third-page"),
                    file: cow!("third.png"),
                },
                &legacy_info,
                &legacy_settings,
            )
            .as_deref(),
        Some("/local--files/other-site/third-page/third.png"),
    );
    assert_eq!(
        handle
            .get_local_file_path_link(
                "some-page/elements.tsv",
                &legacy_info,
                &legacy_settings,
            )
            .as_deref(),
        Some("/local--files/some-page/elements.tsv"),
    );
    assert_eq!(
        handle.get_implicit_attachment_image_links(
            r#"folder\image.png"#,
            None,
            ImageSize::Medium,
            &legacy_info,
            &legacy_settings,
        ),
        Some((
            "/local--resized-images/run-owned:some-page/folder/image.png/medium.jpg"
                .to_owned(),
            "/local--files/run-owned:some-page/folder/image.png".to_owned(),
        )),
    );
    assert_eq!(
        handle.get_implicit_attachment_image_links(
            "photo.jpeg",
            Some("other-page"),
            ImageSize::Medium,
            &legacy_info,
            &legacy_settings,
        ),
        Some((
            "/local--resized-images/other-page/photo.jpeg/medium.jpg".to_owned(),
            "/local--files/other-page/photo.jpeg".to_owned(),
        )),
    );

    settings.allow_local_paths = false;
    assert!(
        handle
            .get_file_link(
                &FileSource::File1 {
                    file: cow!("blocked.png"),
                },
                &info,
                &settings,
            )
            .is_none(),
    );
    assert!(
        handle
            .get_file_link(
                &FileSource::Url(cow!("/local--files/private-page/secret.png")),
                &info,
                &settings,
            )
            .is_none(),
    );
    assert_eq!(
        handle
            .get_file_link(
                &FileSource::Url(cow!("/ordinary-absolute/image.png")),
                &info,
                &settings,
            )
            .as_deref(),
        Some("/ordinary-absolute/image.png"),
    );

    let mut label = String::new();
    handle.get_link_label(
        "sandbox",
        &LinkLocation::Url(cow!("https://example.com")),
        &LinkLabel::Url,
        |text| label.push_str(text),
    );
    assert_eq!(label, "https://example.com");

    label.clear();
    handle.get_link_label(
        "sandbox",
        &LinkLocation::Url(cow!("https://example.com")),
        &LinkLabel::Text(cow!("custom")),
        |text| label.push_str(text),
    );
    assert_eq!(label, "custom");

    label.clear();
    handle.get_link_label(
        "sandbox",
        &LinkLocation::Url(cow!("https://example.com")),
        &LinkLabel::Slug(cow!("slug-label")),
        |text| label.push_str(text),
    );
    assert_eq!(label, "slug-label");

    label.clear();
    let page_ref = crate::data::PageRef::parse("target-page").unwrap();
    handle.get_link_label(
        "sandbox",
        &LinkLocation::Page(page_ref),
        &LinkLabel::Page,
        |text| label.push_str(text),
    );
    assert_eq!(label, "TODO: actual title (sandbox target-page)");

    label.clear();
    let page_ref = crate::data::PageRef::parse("missing").unwrap();
    handle.get_link_label(
        "sandbox",
        &LinkLocation::Page(page_ref),
        &LinkLabel::Page,
        |text| label.push_str(text),
    );
    assert_eq!(label, "missing");

    let karma_cases = [
        (KarmaLevel::Zero, "8976177"),
        (KarmaLevel::One, "172570"),
        (KarmaLevel::Two, "172952"),
        (KarmaLevel::Three, "172904"),
        (KarmaLevel::Four, "6040770"),
        (KarmaLevel::Five, "4598089"),
    ];
    for (karma, user_id) in karma_cases {
        assert!(handle.get_karma_style(karma).contains(user_id));
    }

    let message_cases = [
        ("button-copy-clipboard", "Copy to Clipboard"),
        ("collapsible-open", "+ open block"),
        ("collapsible-hide", "- hide block"),
        ("table-of-contents", "Table of Contents"),
        ("footnote", "Footnote"),
        ("footnote-cite-not-found", "Footnote item not found"),
        ("footnote-block-title", "Footnotes"),
        ("bibliography-reference", "Reference"),
        ("bibliography-block-title", "Bibliography"),
        ("bibliography-cite-not-found-pre", "Bibliography item "),
        ("bibliography-cite-not-found-post", " not found."),
        (
            "bibliography-block-not-found",
            "Bibliography block not found",
        ),
        ("image-context-bad", "No images in this context"),
        ("audio-context-bad", "No audio in this context"),
        ("video-context-bad", "No videos in this context"),
        ("user-missing-pre", ""),
        (
            "user-missing-post",
            " does not match any existing user name",
        ),
        ("unknown-key", "?"),
    ];
    for (key, expected) in message_cases {
        assert_eq!(handle.get_message("default", key), expected);
    }

    assert_eq!(
        handle.post_html(&info, "<p>text</p>"),
        "/some-page/html/86df1c1497ed07c792f444adbdbfa2f9b49c5154-597085764175513802"
    );

    let authored = "X\u{fffd}Y";
    assert_eq!(
        handle.post_html_wikidot(&info, authored, &[]),
        handle.post_html(&info, authored)
    );
    let mixed = "A\u{fffd}B\n\n\u{fffd}1\u{fffd}\n";
    let mut expected = b"A\xef\xbf\xbdB\n\n".to_vec();
    expected.extend_from_slice(&[0xff, b'1', 0xff, b'\n']);
    assert_eq!(
        handle.post_html_wikidot(&info, mixed, &[7, 11]),
        handle.post_html_bytes(&info, &expected)
    );
    assert_eq!(
        handle.post_code(NonZeroUsize::new(7).unwrap(), "code"),
        "/code/7"
    );
    assert_eq!(
        BuildSiteUrl::build_url(&handle, "sandbox", "page/edit", Some("/true")),
        "https://sandbox.wikijump.com/page/edit/true",
    );
    assert_eq!(
        BuildSiteUrl::build_url(&handle, "sandbox", "page", None),
        "https://sandbox.wikijump.com/page",
    );
}

#[test]
fn handle_falls_back_for_mismatched_link_labels() {
    let handle = Handle;
    let mut label = String::new();

    let page_ref = crate::data::PageRef::parse("target-page").unwrap();
    handle.get_link_label(
        "sandbox",
        &LinkLocation::Page(page_ref),
        &LinkLabel::Url,
        |text| label.push_str(text),
    );
    assert_eq!(label, "target-page");

    label.clear();
    handle.get_link_label(
        "sandbox",
        &LinkLocation::Url(cow!("https://example.com")),
        &LinkLabel::Page,
        |text| label.push_str(text),
    );
    assert_eq!(label, "https://example.com");
}

#[test]
fn handle_localizes_all_render_messages_to_japanese() {
    let handle = Handle;
    let message_cases = [
        ("button-copy-clipboard", "クリップボードにコピー"),
        ("collapsible-open", "+ ブロックを開く"),
        ("collapsible-hide", "- ブロックを隠す"),
        ("toc-fold", "折り畳む"),
        ("toc-unfold", "表示"),
        ("table-of-contents", "目次"),
        ("footnote", "脚注"),
        ("footnote-cite-not-found", "脚注項目が見つかりません"),
        ("footnote-block-title", "脚注"),
        ("bibliography-reference", "参照"),
        ("bibliography-block-title", "参考文献"),
        ("bibliography-cite-not-found-pre", "参考文献項目 "),
        ("bibliography-cite-not-found-post", " が見つかりません"),
        (
            "bibliography-block-not-found",
            "参考文献ブロックが見つかりません",
        ),
        ("image-context-bad", "このコンテキストには画像がありません"),
        ("audio-context-bad", "このコンテキストには音声がありません"),
        ("video-context-bad", "このコンテキストには動画がありません"),
        ("user-missing-pre", ""),
        (
            "user-missing-post",
            "に合致するユーザーネームは存在しません",
        ),
    ];

    for (key, expected) in message_cases {
        assert_eq!(handle.get_message("ja-JP", key), expected);
    }
    assert_eq!(handle.get_message("ja-JP", "unknown-key"), "?");
}

#[cfg(test)]
mod targeted_residual_tests {
    use super::*;
    use crate::layout::Layout;
    use crate::settings::WikitextMode;

    #[test]
    fn handle_residual_contract_branches() {
        crate::test::logging::enable_trace_logging();
        let handle = Handle;
        let info = PageInfo::dummy();
        let legacy_settings =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let wj_settings =
            WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);

        let debug = format!("{:?}", UserInfoResolverRef::new(&handle));
        assert!(debug.contains("UserInfoResolverRef"));

        let mut module_output = String::new();
        handle.render_module(&mut module_output, &Module::rate());
        let _ = handle.get_page_title("sandbox", "page");
        let _ = handle.get_page_exists("sandbox", "missing");
        let _ = handle.get_user_info("ExampleUser");
        assert_eq!(handle.get_message("default", "unknown-key"), "?");

        assert_eq!(
            handle
                .get_file_link(
                    &FileSource::File1 {
                        file: cow!("/leading.png"),
                    },
                    &info,
                    &legacy_settings,
                )
                .as_deref(),
            Some("/local--files/leading.png"),
        );
        assert_eq!(
            handle
                .get_local_file_path_link("page/file.png", &info, &wj_settings)
                .as_deref(),
            Some("https://sandbox.wjfiles.com/local--files/page/file.png"),
        );

        let mut blocked_settings = legacy_settings.clone();
        blocked_settings.allow_local_paths = false;
        assert!(
            handle
                .get_local_file_path_link("page/file.png", &info, &blocked_settings)
                .is_none()
        );
        assert!(
            handle
                .get_file_link(
                    &FileSource::Url(cow!("/local--files/blocked.png")),
                    &info,
                    &blocked_settings,
                )
                .is_none()
        );
        assert!(
            handle
                .get_implicit_attachment_image_links(
                    "file.png",
                    None,
                    ImageSize::Medium,
                    &info,
                    &wj_settings,
                )
                .is_none()
        );
        assert!(
            handle
                .get_implicit_attachment_image_links(
                    "file.png",
                    None,
                    ImageSize::Medium,
                    &info,
                    &blocked_settings,
                )
                .is_none()
        );

        let mut default_category_info = PageInfo::dummy();
        default_category_info.category = Some(cow!("_default"));
        assert_eq!(
            handle.get_implicit_attachment_image_links(
                "file.png",
                None,
                ImageSize::Square,
                &default_category_info,
                &legacy_settings,
            ),
            Some((
                "/local--resized-images/some-page/file.png/square.jpg".to_owned(),
                "/local--files/some-page/file.png".to_owned(),
            )),
        );
        assert_eq!(
            handle.get_implicit_attachment_image_links(
                "data:image/png;base64,abc",
                Some(""),
                ImageSize::Thumbnail,
                &default_category_info,
                &legacy_settings,
            ),
            Some((
                "/local--resized-images/data:image/png;base64,abc/thumbnail.jpg"
                    .to_owned(),
                "/local--files/data:image/png;base64,abc".to_owned(),
            )),
        );
        assert_eq!(
            handle.get_implicit_attachment_image_links(
                "'quoted/file.png'",
                Some(""),
                ImageSize::Small,
                &default_category_info,
                &legacy_settings,
            ),
            Some((
                "/local--resized-images/'quoted/file.png'/small.jpg".to_owned(),
                "/local--files/'quoted/file.png'".to_owned(),
            )),
        );

        let mut label = String::new();
        let page_ref = crate::data::PageRef::parse("target-page").unwrap();
        handle.get_link_label(
            "sandbox",
            &LinkLocation::Page(page_ref),
            &LinkLabel::Url,
            |text| label.push_str(text),
        );
        assert_eq!(label, "target-page");
        label.clear();
        handle.get_link_label(
            "sandbox",
            &LinkLocation::Url(cow!("https://example.com")),
            &LinkLabel::Page,
            |text| label.push_str(text),
        );
        assert_eq!(label, "https://example.com");

        let expected = [0xffu8];
        assert_eq!(
            handle.post_html_wikidot(&info, "abc", &[100, 0, 0]),
            handle.post_html_bytes(&info, &expected),
        );
    }

    #[test]
    fn render_handle_traits_defaults_and_adapters_are_covered() {
        use crate::data::PageRef;
        use crate::tree::{CodeBlock, Embed, EmbedVideo, Gallery, GallerySelection};

        let handle = Handle;
        let info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        assert!(ModuleInvocationId(0) < ModuleInvocationId(1));

        let code = CodeBlock::default();
        let embed = Embed::Youtube {
            video_id: cow!("dQw4w9WgXcQ"),
        };
        let video: EmbedVideo<'static> = serde_json::from_value(serde_json::json!({
            "source": "[[embedvideo]]x[[/embedvideo]]",
            "payload": "x",
            "source-sha256": "3fae258c60bdff17d63e002c4c8850beca83f7294c721c0ffa3a0ca201e241e3",
        }))
        .unwrap();
        let gallery = Gallery::new_cow(
            Cow::Borrowed("[[gallery]]"),
            Vec::new(),
            GallerySelection::CurrentPageFiles,
        );
        let social = SocialButtons::parse("reddit");

        assert!(
            handle
                .file_url(
                    &FileSource::Url(cow!("https://example.com")),
                    &info,
                    &settings
                )
                .is_none()
        );
        assert!(
            handle
                .code_block_link_url(&code, NonZeroUsize::new(1).unwrap(), &info)
                .is_none()
        );
        assert!(handle.html_block_url(0, "<p>x</p>", &info).is_none());
        assert_eq!(
            handle.resolve_embed(&embed, &info, &settings),
            EmbedPolicyOutcome::Default,
        );
        assert_eq!(
            handle.resolve_embed_video(&video, &info, &settings),
            EmbedPolicyOutcome::Default,
        );
        assert!(handle.render_gallery(&gallery, &info, &settings).is_none());
        assert!(handle.render_social(&social, &info, &settings).is_none());
        assert!(handle.mailto_enabled());
        assert!(handle.wikidot_tabview_init_script().is_none());

        #[cfg(feature = "html")]
        {
            struct StaticResolver {
                images: Vec<String>,
            }
            impl PageExistenceResolver for StaticResolver {
                fn current_page_images(&self) -> Option<&[String]> {
                    Some(&self.images)
                }

                fn page_exists(&self, _site: &str, page: &str) -> bool {
                    page == "exists"
                }

                fn page_title(&self, _site: &str, page: &str) -> Option<String> {
                    (page == "exists").then(|| "Exists Title".to_owned())
                }
            }
            impl UserInfoResolver for StaticResolver {
                fn user_info(&self, name: &str) -> Option<UserInfo<'static>> {
                    (name == "alice").then(UserInfo::dummy)
                }
            }

            let resolver = StaticResolver {
                images: vec!["one.png".to_owned()],
            };
            let legacy = LegacyResolverHandle::new(&resolver, &resolver);
            assert!(format!("{legacy:?}").contains("LegacyResolverHandle"));
            assert_eq!(
                legacy.current_page_images(),
                Some(resolver.images.as_slice())
            );
            assert!(legacy.page_exists("site", "exists"));
            assert!(!legacy.page_exists("site", "missing"));
            assert_eq!(
                legacy.page_title("site", "exists").as_deref(),
                Some("Exists Title"),
            );
            assert!(legacy.user_info("alice").is_some());
            assert!(legacy.user_info("bob").is_none());

            let handle_ref = RenderHandleRef::new(&legacy);
            assert!(format!("{handle_ref:?}").contains("RenderHandleRef"));
            assert!(handle_ref.get().mailto_enabled());

            let mut styles = Vec::new();
            let mut meta = Vec::new();
            let mut backlinks = Backlinks::new();
            let mut reqs = Vec::new();
            let mut module_ctx = ModuleRenderContext::new(
                ModuleInvocationId(3),
                &info,
                &settings,
                &mut styles,
                &mut meta,
                &mut backlinks,
                &mut reqs,
                true,
                false,
            );
            assert!(format!("{module_ctx:?}").contains("ModuleRenderContext"));
            assert_eq!(module_ctx.invocation_id(), ModuleInvocationId(3));
            assert_eq!(module_ctx.page_info().page, info.page);
            assert_eq!(module_ctx.settings().layout, Layout::Wikidot);
            assert_eq!(module_ctx.layout(), Layout::Wikidot);
            assert!(module_ctx.inside_footnote());
            assert!(!module_ctx.inside_bibliography());
            module_ctx.push_style(".x{color:red}".to_owned());
            module_ctx.push_meta(HtmlMeta {
                tag_type: crate::render::html::HtmlMetaType::Name,
                name: "x".to_owned(),
                value: "y".to_owned(),
            });
            let mut extra_backlinks = Backlinks::new();
            extra_backlinks
                .included_pages
                .push(PageRef::page_only("inc"));
            extra_backlinks
                .internal_links
                .push(PageRef::page_only("target"));
            extra_backlinks
                .external_links
                .push(Cow::Borrowed("https://example.com"));
            module_ctx.extend_backlinks(&extra_backlinks);
            module_ctx.require_resource(HtmlResourceRequirement::wikidot_tab_view(
                "wiki-tabview-0123456789abcdef0123456789abcdef".to_owned(),
            ));
            assert_eq!(
                ModuleRenderer::render_module(&handle, &Module::rate(), &mut module_ctx),
                ModuleRenderOutcome::Unhandled,
            );
            assert_eq!(styles, vec![".x{color:red}".to_owned()]);
            assert_eq!(meta.len(), 1);
            assert_eq!(backlinks.included_pages.len(), 1);
            assert_eq!(backlinks.internal_links.len(), 1);
            assert_eq!(backlinks.external_links.len(), 1);
            assert_eq!(reqs.len(), 1);
        }
    }
}
