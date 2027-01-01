/*
 * render/html/context.rs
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

use super::builder::HtmlBuilder;
use super::escape::{
    escape, escape_preserving_nul, escape_wikidot_attribute,
    escape_wikidot_attribute_preserving_nul, escape_wikidot_iframe_attribute,
    escape_wikidot_raw, escape_wikidot_text, escape_wikidot_text_content,
    escape_wikidot_text_content_preserving_nul, escape_wikidot_text_preserving_nul,
};
use super::meta::{HtmlMeta, HtmlMetaType};
use super::output::{HtmlOutput, HtmlResourceRequirement};
use super::random::Random;
use crate::data::PageRef;
use crate::data::{Backlinks, PageInfo};
use crate::info;
use crate::layout::Layout;
use crate::next_index::{Incrementer, NextIndex, TableOfContentsIndex};
use crate::render::{Handle, ModuleRenderContext, RenderHandle, RenderHandleRef};
use crate::settings::WikitextSettings;
use crate::tree::{
    AttributeMap, Bibliography, BibliographyList, CodeBlock, Element, EmbedVideo,
    Gallery, LinkLocation, ModuleInvocationRef, SocialButtons, StandaloneButtonAction,
    VariableScopes,
};
use crate::url::{HrefKind, classify_href, normalize_href};
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fmt::{self, Write};
use std::num::NonZeroUsize;
use std::rc::Rc;

const MIN_BODY_CAPACITY: usize = 4096;
const MAX_BODY_CAPACITY: usize = 1024 * 1024;

/// Returns whether `name` may address a stored code block.
pub(crate) fn valid_code_link_name(name: &str) -> bool {
    const MAX_CODE_LINK_NAME_CHARS: usize = 32;

    !name.is_empty()
        && name.chars().count() <= MAX_CODE_LINK_NAME_CHARS
        && !name.chars().all(|c| c.is_ascii_digit())
}

fn code_block_owner_map<'e, 't>(
    code_blocks: &'e [CodeBlock<'t>],
) -> HashMap<String, (NonZeroUsize, &'e CodeBlock<'t>)> {
    let mut owners = HashMap::new();

    for (index, block) in (1..).zip(code_blocks) {
        let Some(name) = block.name.as_deref() else {
            continue;
        };

        if valid_code_link_name(name) {
            let index = NonZeroUsize::new(index).expect("one-based code block index");
            owners.entry(name.to_owned()).or_insert((index, block));
        }
    }

    owners
}

pub struct HtmlContext<'i, 'h, 'e, 't>
where
    'e: 't,
{
    body: String,
    meta: Vec<HtmlMeta>,
    styles: Vec<String>,
    resource_requirements: Vec<HtmlResourceRequirement>,
    backlinks: Backlinks<'static>,
    info: &'i PageInfo<'i>,
    handle: &'h Handle,
    render_handle: RenderHandleRef<'h>,
    settings: &'e WikitextSettings,
    random: Random,

    variables: VariableScopes,

    table_of_contents: &'e [Element<'t>],
    footnotes: &'e [Vec<Element<'t>>],
    bibliographies: &'e BibliographyList<'t>,

    pages_exists: HashMap<PageRef, bool>,
    table_of_contents_html: Option<String>,

    code_snippet_index: NonZeroUsize,
    code_block_names: HashSet<String>,
    code_block_owners: HashMap<String, (NonZeroUsize, &'e CodeBlock<'t>)>,
    has_code_block_registry: bool,
    allowed_code_link_names: Option<&'e HashSet<String>>,
    table_of_contents_index: Incrementer,
    equation_index: NonZeroUsize,
    rendering_wikidot_bibliography: bool,
    named_equations: HashMap<String, NonZeroUsize>,
    wikidot_equation_numbers: HashMap<usize, NonZeroUsize>,
    /// Wikidot nested-tabview nav lists keyed by the TabView items-slice
    /// address: the flat Text_Wiki tab lists `(label, spans)` in nav order.
    wikidot_tabview_nav_overrides:
        HashMap<usize, Vec<(String, Vec<AttributeMap<'static>>)>>,
    /// Enclosing legacy Wikidot tabview render depth (0 = outermost view).
    wikidot_tabview_depth: usize,
    /// Escaped `[[/tab]]` literals lifted out of nested tabviews, queued for
    /// emission by the outermost tabview's content (BRIEF-TE54).
    wikidot_tabview_pending_lifts: usize,
    wikidot_tabview_lift_armed: bool,
    bibliography_render_stack: Vec<String>,
    footnote_render_stack: Vec<usize>,
    inside_footnote_block: bool,
    inside_direct_bibliography: bool,
    module_invocations: Vec<ModuleInvocationRef<'e>>,
    module_invocation_index: usize,
    social_index: usize,
    active_footnote_entries: Rc<RefCell<Vec<usize>>>,
    active_bibliography_blocks: Rc<RefCell<Vec<usize>>>,
    wikidot_prev_sibling_is_table: bool,
    skip_inline_resource_planning: Rc<Cell<bool>>,
}

struct InlineResourcePlanningGuard {
    flag: Rc<Cell<bool>>,
    previous: bool,
}

impl Drop for InlineResourcePlanningGuard {
    fn drop(&mut self) {
        self.flag.set(self.previous);
    }
}

pub(crate) struct ActivePathGuard {
    stack: Rc<RefCell<Vec<usize>>>,
    index: usize,
    pushed: bool,
}

impl ActivePathGuard {
    fn enter(stack: &Rc<RefCell<Vec<usize>>>, index: usize) -> Self {
        let mut entries = stack.borrow_mut();
        let pushed = !entries.contains(&index);
        if pushed {
            entries.push(index);
        }
        Self {
            stack: Rc::clone(stack),
            index,
            pushed,
        }
    }

    pub(crate) fn is_active(&self) -> bool {
        self.pushed
    }
}

impl Drop for ActivePathGuard {
    fn drop(&mut self) {
        if self.pushed {
            let mut entries = self.stack.borrow_mut();
            let popped = entries.pop();
            debug_assert_eq!(popped, Some(self.index));
        }
    }
}

impl fmt::Debug for HtmlContext<'_, '_, '_, '_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HtmlContext")
            .field("body", &self.body)
            .field("meta", &self.meta)
            .field("styles", &self.styles)
            .field("resource_requirements", &self.resource_requirements)
            .field("backlinks", &self.backlinks)
            .field("info", &self.info)
            .field("settings", &self.settings)
            .finish_non_exhaustive()
    }
}

impl<'i, 'h, 'e, 't> HtmlContext<'i, 'h, 'e, 't> {
    #[inline]
    pub fn new(
        info: &'i PageInfo<'i>,
        handle: &'h Handle,
        settings: &'e WikitextSettings,
        table_of_contents: &'e [Element<'t>],
        footnotes: &'e [Vec<Element<'t>>],
        bibliographies: &'e BibliographyList<'t>,
        wikitext_len: usize,
    ) -> Self {
        Self::with_handle_and_code_link_allowlist(
            info,
            handle,
            settings,
            table_of_contents,
            footnotes,
            bibliographies,
            &[],
            wikitext_len,
            None,
        )
    }

    /// Builds a context backed by a unified [`RenderHandle`] and an optional
    /// allowlist of normalized code-link names.
    ///
    /// `None` preserves standalone source-order ownership. For `Some`, the
    /// caller is responsible for omitting include-contributed or
    /// collision-unsafe names; omitting a collided name fails closed and
    /// suppresses the link on every copy.
    #[allow(clippy::too_many_arguments)]
    pub fn with_handle_and_code_link_allowlist(
        info: &'i PageInfo<'i>,
        render_handle: &'h dyn RenderHandle,
        settings: &'e WikitextSettings,
        table_of_contents: &'e [Element<'t>],
        footnotes: &'e [Vec<Element<'t>>],
        bibliographies: &'e BibliographyList<'t>,
        code_blocks: &'e [CodeBlock<'t>],
        wikitext_len: usize,
        allowed_code_link_names: Option<&'e HashSet<String>>,
    ) -> Self {
        let estimated_capacity = wikitext_len.saturating_add(wikitext_len / 8);
        let capacity = estimated_capacity.clamp(MIN_BODY_CAPACITY, MAX_BODY_CAPACITY);
        let code_block_owners = code_block_owner_map(code_blocks);

        HtmlContext {
            body: String::with_capacity(capacity),
            meta: Self::initial_metadata(info, settings.layout),
            styles: Vec::new(),
            resource_requirements: Vec::new(),
            backlinks: Backlinks::new(),
            info,
            handle: &Handle,
            render_handle: RenderHandleRef::new(render_handle),
            settings,
            random: Random::default(),
            variables: VariableScopes::new(),
            table_of_contents,
            footnotes,
            bibliographies,
            pages_exists: HashMap::new(),
            table_of_contents_html: None,
            code_snippet_index: NonZeroUsize::new(1).unwrap(),
            code_block_names: HashSet::new(),
            code_block_owners,
            has_code_block_registry: !code_blocks.is_empty(),
            allowed_code_link_names,
            table_of_contents_index: settings.id_indexer(),
            equation_index: NonZeroUsize::new(1).unwrap(),
            rendering_wikidot_bibliography: false,
            named_equations: HashMap::new(),
            wikidot_equation_numbers: HashMap::new(),
            wikidot_tabview_nav_overrides: HashMap::new(),
            wikidot_tabview_depth: 0,
            wikidot_tabview_pending_lifts: 0,
            wikidot_tabview_lift_armed: false,
            bibliography_render_stack: Vec::new(),
            footnote_render_stack: Vec::new(),
            inside_footnote_block: false,
            inside_direct_bibliography: false,
            module_invocations: Vec::new(),
            module_invocation_index: 0,
            social_index: 0,
            active_footnote_entries: Rc::new(RefCell::new(Vec::new())),
            active_bibliography_blocks: Rc::new(RefCell::new(Vec::new())),
            wikidot_prev_sibling_is_table: false,
            skip_inline_resource_planning: Rc::new(Cell::new(false)),
        }
    }

    #[inline]
    pub(in crate::render::html) fn skip_inline_resource_planning(&self) -> bool {
        self.skip_inline_resource_planning.get()
    }

    pub(in crate::render::html) fn with_inline_resource_planning_skipped<T>(
        &mut self,
        skip: bool,
        render: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let previous = self.skip_inline_resource_planning.replace(skip);
        let _guard = InlineResourcePlanningGuard {
            flag: Rc::clone(&self.skip_inline_resource_planning),
            previous,
        };
        render(self)
    }

    #[inline]
    pub fn set_wikidot_prev_sibling_is_table(&mut self, prev: bool) {
        self.wikidot_prev_sibling_is_table = prev;
    }

    #[inline]
    pub fn wikidot_prev_sibling_is_table(&self) -> bool {
        self.wikidot_prev_sibling_is_table
    }

    fn initial_metadata(info: &PageInfo<'i>, layout: Layout) -> Vec<HtmlMeta> {
        let content_type = HtmlMeta {
            tag_type: HtmlMetaType::HttpEquiv,
            name: str!("Content-Type"),
            value: str!("text/html"),
        };
        let generator = HtmlMeta {
            tag_type: HtmlMetaType::Name,
            name: str!("generator"),
            value: format!("{} {}", *info::VERSION, layout.description()),
        };
        let mut description_value = str!(info.title);
        if let Some(ref alt_title) = info.alt_title {
            description_value.push_str(" - ");
            description_value.push_str(alt_title);
        }
        let description = HtmlMeta {
            tag_type: HtmlMetaType::Name,
            name: str!("description"),
            value: description_value,
        };
        let keywords = HtmlMeta {
            tag_type: HtmlMetaType::Name,
            name: str!("keywords"),
            value: info.tags.join(","),
        };

        vec![content_type, generator, description, keywords]
    }

    #[inline]
    pub fn info(&self) -> &PageInfo<'i> {
        self.info
    }

    #[inline]
    pub fn settings(&self) -> &WikitextSettings {
        self.settings
    }

    #[inline]
    pub fn layout(&self) -> Layout {
        self.settings.layout
    }

    #[inline]
    pub fn handle(&self) -> &'h Handle {
        self.handle
    }

    #[inline]
    pub(crate) fn user_info(&self, name: &str) -> Option<crate::data::UserInfo<'static>> {
        self.render_handle.get().user_info(name)
    }

    #[inline]
    pub(crate) fn inside_footnote_block(&self) -> bool {
        self.inside_footnote_block
    }

    #[inline]
    pub(crate) fn set_inside_footnote_block(&mut self, value: bool) {
        self.inside_footnote_block = value;
    }

    #[inline]
    pub(crate) fn inside_direct_bibliography(&self) -> bool {
        self.inside_direct_bibliography
    }

    #[inline]
    pub(crate) fn set_inside_direct_bibliography(&mut self, value: bool) {
        self.inside_direct_bibliography = value;
    }

    #[inline]
    pub(crate) fn inside_footnote(&self) -> bool {
        self.inside_footnote_block || !self.footnote_render_stack.is_empty()
    }

    #[inline]
    pub(crate) fn inside_bibliography(&self) -> bool {
        self.rendering_wikidot_bibliography
            || self.inside_direct_bibliography
            || !self.bibliography_render_stack.is_empty()
    }

    pub(crate) fn set_module_invocations(
        &mut self,
        invocations: Vec<ModuleInvocationRef<'e>>,
    ) {
        self.module_invocations = invocations;
        self.module_invocation_index = 0;
    }

    pub(crate) fn assert_module_invocations_consumed(&self) {
        assert_eq!(
            self.module_invocation_index,
            self.module_invocations.len(),
            "planned module invocations were not fully consumed",
        );
    }

    pub(crate) fn footnote_entry_guard(&self, index: usize) -> ActivePathGuard {
        ActivePathGuard::enter(&self.active_footnote_entries, index)
    }

    pub(crate) fn bibliography_block_guard(&self, index: usize) -> ActivePathGuard {
        ActivePathGuard::enter(&self.active_bibliography_blocks, index)
    }

    pub(crate) fn with_module_render_context<R>(
        &mut self,
        module: &crate::tree::Module<'_>,
        f: impl FnOnce(&'h dyn RenderHandle, &mut ModuleRenderContext<'_>) -> R,
    ) -> R {
        let planned = &self.module_invocations[self.module_invocation_index];
        self.module_invocation_index += 1;
        assert_eq!(module, planned.module);
        let inside_footnote = self.inside_footnote();
        let inside_bibliography = self.inside_bibliography();
        assert_eq!(planned.inside_footnote, inside_footnote);
        assert_eq!(planned.inside_bibliography, inside_bibliography);
        let handle = self.render_handle.get();
        let mut module_ctx = ModuleRenderContext::new(
            planned.id,
            self.info,
            self.settings,
            &mut self.styles,
            &mut self.meta,
            &mut self.backlinks,
            &mut self.resource_requirements,
            inside_footnote,
            inside_bibliography,
        );
        f(handle, &mut module_ctx)
    }

    #[inline]
    pub fn random(&mut self) -> &mut Random {
        &mut self.random
    }

    #[inline]
    pub(crate) fn rendering_wikidot_bibliography(&self) -> bool {
        self.rendering_wikidot_bibliography
    }

    #[inline]
    pub(crate) fn set_rendering_wikidot_bibliography(&mut self, value: bool) {
        self.rendering_wikidot_bibliography = value;
    }

    #[inline]
    pub fn language(&self) -> &str {
        &self.info.language
    }

    #[inline]
    pub fn variables(&self) -> &VariableScopes {
        &self.variables
    }

    #[inline]
    pub fn variables_mut(&mut self) -> &mut VariableScopes {
        &mut self.variables
    }

    #[inline]
    pub fn table_of_contents(&self) -> &'e [Element<'t>] {
        self.table_of_contents
    }

    #[inline]
    pub fn footnotes(&self) -> &'e [Vec<Element<'t>>] {
        self.footnotes
    }

    #[inline]
    pub fn get_bibliography(&self, index: usize) -> Option<&'e Bibliography<'t>> {
        self.bibliographies.get_bibliography_opt(index)
    }

    pub fn get_bibliography_ref(
        &self,
        label: &str,
    ) -> Option<(usize, &'e [Element<'t>])> {
        self.bibliographies.get_reference(label)
    }

    pub fn enter_bibliography_ref(&mut self, label: &str) -> bool {
        let render_stack = &self.bibliography_render_stack;
        let already_rendering = render_stack.iter().any(|item| item == label);

        if already_rendering {
            false
        } else {
            self.bibliography_render_stack.push(str!(label));
            true
        }
    }

    pub fn exit_bibliography_ref(&mut self, label: &str) {
        let popped = self.bibliography_render_stack.pop();
        debug_assert_eq!(popped.as_deref(), Some(label));
    }

    pub fn enter_footnote_ref(&mut self, index: usize) -> bool {
        if self.footnote_render_stack.contains(&index) {
            false
        } else {
            self.footnote_render_stack.push(index);
            true
        }
    }

    pub fn exit_footnote_ref(&mut self, index: usize) {
        let popped = self.footnote_render_stack.pop();
        debug_assert_eq!(popped, Some(index));
    }

    pub fn next_code_snippet_index(&mut self) -> NonZeroUsize {
        let next = NonZeroUsize::new(self.code_snippet_index.get() + 1).unwrap();
        std::mem::replace(&mut self.code_snippet_index, next)
    }

    /// Returns whether this is the first rendered code block to emit a link
    /// for `name`.
    pub fn claim_code_block_name(&mut self, name: &str) -> bool {
        self.code_block_names.insert(name.to_owned())
    }

    /// The first code block in source order carrying `name`, when the tree
    /// supplied a code-block registry.
    pub(crate) fn code_block_owner(
        &self,
        name: &str,
    ) -> Option<(NonZeroUsize, &'e CodeBlock<'t>)> {
        self.code_block_owners.get(name).copied()
    }

    #[inline]
    pub(crate) fn has_code_block_registry(&self) -> bool {
        self.has_code_block_registry
    }

    #[inline]
    pub(crate) fn code_link_name_allowed(&self, name: &str) -> bool {
        match self.allowed_code_link_names {
            Some(allowed) => allowed.contains(name),
            None => true,
        }
    }

    #[inline]
    pub fn next_table_of_contents_index(&mut self) -> Option<usize> {
        self.table_of_contents_index.next()
    }

    pub fn next_equation_index(&mut self) -> NonZeroUsize {
        let next = NonZeroUsize::new(self.equation_index.get() + 1).unwrap();
        std::mem::replace(&mut self.equation_index, next)
    }

    pub fn register_named_equation(&mut self, name: &str, index: NonZeroUsize) {
        self.named_equations.insert(name.to_owned(), index);
    }

    pub fn get_named_equation(&self, name: &str) -> Option<NonZeroUsize> {
        self.named_equations.get(name).copied()
    }

    /// Wikidot numbers a `[[math]]` block where its source sits, so the
    /// number is fixed before rendering; keyed by the element's address in
    /// the syntax tree.
    pub fn assign_wikidot_equation_number(
        &mut self,
        element: usize,
        index: NonZeroUsize,
    ) {
        self.wikidot_equation_numbers.insert(element, index);
    }

    pub fn wikidot_equation_number(&self, element: usize) -> Option<NonZeroUsize> {
        self.wikidot_equation_numbers.get(&element).copied()
    }

    /// Nested-tabview nav list for a TabView items slice, if the
    /// Text_Wiki flat-list simulation permuted it.
    pub(crate) fn assign_wikidot_tabview_nav(
        &mut self,
        items: usize,
        nav: Vec<(String, Vec<AttributeMap<'static>>)>,
    ) {
        self.wikidot_tabview_nav_overrides.insert(items, nav);
    }

    pub(crate) fn wikidot_tabview_nav(
        &self,
        items: usize,
    ) -> Option<&Vec<(String, Vec<AttributeMap<'static>>)>> {
        self.wikidot_tabview_nav_overrides.get(&items)
    }

    /// Current legacy Wikidot tabview nesting depth (0 = outermost view).
    pub(crate) fn wikidot_tabview_depth(&self) -> usize {
        self.wikidot_tabview_depth
    }

    pub(crate) fn set_wikidot_tabview_depth(&mut self, depth: usize) {
        self.wikidot_tabview_depth = depth;
    }

    pub(crate) fn queue_wikidot_tabview_lift(&mut self) {
        self.wikidot_tabview_pending_lifts += 1;
        self.wikidot_tabview_lift_armed = false;
    }

    pub(crate) fn take_wikidot_tabview_lifts(&mut self) -> usize {
        std::mem::take(&mut self.wikidot_tabview_pending_lifts)
    }

    pub(crate) fn wikidot_tabview_lift_armed(&self) -> bool {
        self.wikidot_tabview_lift_armed
    }

    pub(crate) fn arm_wikidot_tabview_lift(&mut self) {
        self.wikidot_tabview_lift_armed = true;
    }

    pub fn continue_equation_index_at(&mut self, index: NonZeroUsize) {
        self.equation_index = index;
    }

    #[inline]
    pub fn get_footnote(&self, index_one: NonZeroUsize) -> Option<&'e [Element<'t>]> {
        self.footnotes
            .get(usize::from(index_one) - 1)
            .map(|elements| elements.as_slice())
    }

    #[inline]
    pub fn add_link(&mut self, link: &LinkLocation) {
        match link {
            LinkLocation::Page(page) => {
                self.backlinks.internal_links.push(page.to_owned());
            }
            LinkLocation::Url(link) => {
                let href_kind = classify_href(link);

                match href_kind {
                    HrefKind::NoOp | HrefKind::Invalid | HrefKind::Anchor => {
                        trace!("Ignoring href that does not record a backlink");
                    }
                    HrefKind::External => {
                        let normalized = normalize_href(link, None).into_owned();
                        let external_links = &mut self.backlinks.external_links;
                        external_links.push(normalized.into());
                    }
                    HrefKind::AbsolutePath => {
                        let normalized = normalize_href(link, None);
                        let link = &normalized[1..];
                        if !link.is_empty() {
                            let page_ref = PageRef::page_only(cow!(link));
                            self.backlinks.internal_links.push(page_ref.to_owned());
                        }
                    }
                    HrefKind::Relative => {
                        let link = link.as_ref();
                        if !link.is_empty() {
                            let page_ref = PageRef::page_only(cow!(link));
                            self.backlinks.internal_links.push(page_ref.to_owned());
                        }
                    }
                }
            }
        }
    }

    pub fn add_freelink(&mut self, link: &LinkLocation) {
        match link {
            LinkLocation::Url(url) => {
                self.backlinks
                    .external_links
                    .push(Cow::Owned(url.as_ref().to_owned()));
            }
            LinkLocation::Page(page) => {
                self.backlinks.internal_links.push(page.to_owned());
            }
        }
    }

    pub(crate) fn current_page_images(&self) -> Option<&[String]> {
        self.render_handle.get().current_page_images()
    }

    pub fn page_exists(&mut self, page_ref: &PageRef) -> bool {
        let (site, page, _) = page_ref.fields_or(&self.info.site);

        match self.pages_exists.get(page_ref) {
            Some(exists) => *exists,
            None => {
                let exists = self.render_handle.get().page_exists(site, page);
                self.pages_exists.insert(page_ref.to_owned(), exists);
                exists
            }
        }
    }

    pub fn page_title(&self, page_ref: &PageRef) -> Option<String> {
        let (site, page, _) = page_ref.fields_or(&self.info.site);
        self.render_handle.get().page_title(site, page)
    }

    #[inline]
    pub fn buffer(&mut self) -> &mut String {
        &mut self.body
    }

    #[inline]
    pub fn push_raw(&mut self, ch: char) {
        self.buffer().push(ch);
    }

    #[inline]
    pub fn push_raw_str(&mut self, s: &str) {
        self.buffer().push_str(s);
    }

    #[inline]
    pub fn push_escaped(&mut self, s: &str) {
        if self.layout().legacy() {
            escape_wikidot_text(self.buffer(), s);
        } else {
            escape(self.buffer(), s);
        }
    }

    #[inline]
    pub fn push_escaped_text(&mut self, s: &str) {
        if self.layout().legacy() {
            escape_wikidot_text_content(self.buffer(), s);
        } else {
            escape(self.buffer(), s);
        }
    }

    #[inline]
    pub fn push_escaped_text_preserving_nul(&mut self, s: &str) {
        if self.layout().legacy() {
            escape_wikidot_text_content_preserving_nul(self.buffer(), s);
        } else {
            escape_preserving_nul(self.buffer(), s);
        }
    }

    #[inline]
    pub fn push_escaped_wikidot_raw(&mut self, s: &str) {
        escape_wikidot_raw(self.buffer(), s);
    }

    #[inline]
    pub fn push_escaped_wikidot_attribute(&mut self, s: &str) {
        escape_wikidot_attribute(self.buffer(), s);
    }

    #[inline]
    pub fn push_escaped_wikidot_iframe_attribute(&mut self, s: &str) {
        escape_wikidot_iframe_attribute(self.buffer(), s);
    }

    #[inline]
    pub fn push_escaped_wikidot_attribute_preserving_nul(&mut self, s: &str) {
        escape_wikidot_attribute_preserving_nul(self.buffer(), s);
    }

    #[inline]
    pub fn push_escaped_preserving_nul(&mut self, s: &str) {
        if self.layout().legacy() {
            escape_wikidot_text_preserving_nul(self.buffer(), s);
        } else {
            escape_preserving_nul(self.buffer(), s);
        }
    }

    pub fn push_cached_table_of_contents<F>(&mut self, render: F)
    where
        F: FnOnce(&mut Self),
    {
        // The rendered TOC is cached as its own string, not as a range
        // into the body: replaying appends the cache directly, with no
        // intermediate copy, and later body edits cannot shift the
        // cached content the way they could shift a stored range.
        if let Some(table_of_contents_html) = self.table_of_contents_html.take() {
            self.push_raw_str(&table_of_contents_html);
            self.table_of_contents_html = Some(table_of_contents_html);
        } else {
            let start = self.body.len();
            render(self);
            let end = self.body.len();
            self.table_of_contents_html = Some(self.body[start..end].to_owned());
        }
    }

    #[inline]
    pub fn html(&mut self) -> HtmlBuilder<'_, 'i, 'h, 'e, 't> {
        HtmlBuilder::new(self)
    }

    #[inline]
    pub fn add_style(&mut self, css: String) {
        self.styles.push(css);
    }

    pub(super) fn require_wikidot_tab_view(&mut self, id: String) {
        self.resource_requirements
            .push(HtmlResourceRequirement::wikidot_tab_view(id));
    }

    pub(super) fn require_standalone_button(
        &mut self,
        id: String,
        action: &StandaloneButtonAction<'_>,
    ) {
        self.resource_requirements
            .push(HtmlResourceRequirement::standalone_button(id, action));
    }

    pub(super) fn require_embed_video(
        &mut self,
        id: String,
        embed_video: &EmbedVideo<'_>,
    ) {
        self.resource_requirements
            .push(HtmlResourceRequirement::embed_video(id, embed_video));
    }

    pub(super) fn require_gallery(&mut self, id: String, gallery: &Gallery<'_>) {
        self.resource_requirements
            .push(HtmlResourceRequirement::gallery(id, gallery));
    }

    pub(super) fn next_social_index(&mut self) -> usize {
        let index = self.social_index;
        self.social_index += 1;
        index
    }

    pub(super) fn resource_policy(
        &self,
    ) -> &'h dyn crate::render::ResourcePolicyResolver {
        self.render_handle.get()
    }

    pub(super) fn require_social(&mut self, id: String, social: &SocialButtons) {
        self.resource_requirements
            .push(HtmlResourceRequirement::social(id, social));
    }
}

impl<'i, 'h, 'e, 't> From<HtmlContext<'i, 'h, 'e, 't>> for HtmlOutput {
    #[inline]
    fn from(ctx: HtmlContext<'i, 'h, 'e, 't>) -> HtmlOutput {
        let mut body = ctx.body;
        if body.len() < body.capacity() / 4 {
            body.shrink_to_fit();
        }

        HtmlOutput {
            body,
            meta: ctx.meta,
            styles: ctx.styles,
            resource_requirements: ctx.resource_requirements,
            backlinks: ctx.backlinks,
        }
    }
}

impl Write for HtmlContext<'_, '_, '_, '_> {
    #[inline]
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.buffer().write_str(s)
    }
}

impl NextIndex<TableOfContentsIndex> for HtmlContext<'_, '_, '_, '_> {
    #[inline]
    fn next(&mut self) -> Option<usize> {
        self.next_table_of_contents_index()
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_utils::context;
    use super::*;
    use crate::data::PageInfo;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{Bibliography, BibliographyList, VariableMap};

    #[test]
    fn initial_metadata_includes_alt_title_in_description() {
        let mut info = PageInfo::dummy();
        info.alt_title = Some(cow!("Alternate"));

        let output = HtmlOutput::from(context(&info));
        let description = output
            .meta
            .iter()
            .find(|meta| meta.name == "description")
            .expect("description metadata should be present");

        assert_eq!(description.value, "A page for the age - Alternate");
    }

    #[test]
    fn html_context_tracks_indices_and_link_backlinks() {
        let info = PageInfo::dummy();
        let mut ctx = context(&info);

        assert_eq!(ctx.next_code_snippet_index().get(), 1);
        assert_eq!(ctx.next_code_snippet_index().get(), 2);
        assert_eq!(ctx.next_equation_index().get(), 1);
        assert_eq!(ctx.next_equation_index().get(), 2);
        ctx.add_link(&LinkLocation::Url(cow!("javascript:;")));
        ctx.add_link(&LinkLocation::Url(cow!("javascript:alert(1)")));
        ctx.add_link(&LinkLocation::Url(cow!("#local-anchor")));
        ctx.add_link(&LinkLocation::Url(cow!("/")));
        ctx.add_link(&LinkLocation::Url(cow!("/local-page")));
        ctx.add_link(&LinkLocation::Url(cow!("")));
        ctx.add_link(&LinkLocation::Url(cow!("plain-page")));
        ctx.add_link(&LinkLocation::Url(cow!("https://example.com/path")));
        ctx.add_link(&LinkLocation::Url(cow!("//example.com/protocol-relative")));

        let direct_page = PageRef::page_only("direct-page");
        ctx.add_link(&LinkLocation::Page(direct_page.clone()));

        let output = HtmlOutput::from(ctx);
        assert_eq!(
            output.backlinks.internal_links,
            vec![
                PageRef::page_only("local-page"),
                PageRef::page_only("plain-page"),
                direct_page,
            ],
        );
        assert_eq!(
            output.backlinks.external_links,
            vec![
                cow!("https://example.com/path"),
                cow!("//example.com/protocol-relative"),
            ],
        );
        assert!(output.backlinks.included_pages.is_empty());
        assert!(output.styles.is_empty());
    }

    #[test]
    fn html_context_bibliography_render_stack_detects_cycles() {
        let info = PageInfo::dummy();
        let mut ctx = context(&info);

        assert!(ctx.enter_bibliography_ref("alpha"));
        assert!(!ctx.enter_bibliography_ref("alpha"));
        assert!(ctx.enter_bibliography_ref("beta"));

        ctx.exit_bibliography_ref("beta");
        assert!(!ctx.enter_bibliography_ref("alpha"));
        ctx.exit_bibliography_ref("alpha");
        assert!(ctx.enter_bibliography_ref("alpha"));
        ctx.exit_bibliography_ref("alpha");
    }

    #[test]
    fn html_context_accessors_cache_and_buffers() {
        let info = PageInfo::dummy();
        let handle = Handle;
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let table_of_contents = [Element::Text(cow!("toc"))];
        let footnotes = [vec![Element::Text(cow!("footnote"))]];
        let mut bibliography = Bibliography::new();
        bibliography.add(cow!("alpha"), vec![Element::Text(cow!("reference"))]);
        let mut bibliographies = BibliographyList::new();
        bibliographies.push(bibliography);
        let mut ctx = HtmlContext::new(
            &info,
            &handle,
            &settings,
            &table_of_contents,
            &footnotes,
            &bibliographies,
            10,
        );

        assert_eq!(ctx.info().page, info.page);
        assert_eq!(ctx.settings().layout, Layout::Wikijump);
        assert_eq!(ctx.layout(), Layout::Wikijump);
        assert!(ctx.handle().get_page_exists(&info.site, "present"));
        assert_eq!(ctx.language(), info.language);
        assert_eq!(ctx.table_of_contents(), &table_of_contents);
        assert_eq!(ctx.footnotes(), &footnotes);
        assert_eq!(
            ctx.get_footnote(NonZeroUsize::new(1).unwrap()),
            Some(footnotes[0].as_slice()),
        );
        assert_eq!(ctx.get_footnote(NonZeroUsize::new(2).unwrap()), None);
        assert_eq!(ctx.get_bibliography(0).unwrap().slice().len(), 1);
        assert!(ctx.get_bibliography(1).is_none());
        assert_eq!(ctx.get_bibliography_ref("alpha").unwrap().0, 1);

        let mut variables = VariableMap::new();
        variables.insert(cow!("name"), cow!("value"));
        ctx.variables_mut().push_scope(&variables);
        assert_eq!(ctx.variables().get("name"), Some("value"));
        ctx.variables_mut().pop_scope();

        let missing = PageRef::page_only("missing");
        assert!(!ctx.page_exists(&missing));
        assert!(!ctx.page_exists(&missing));
        let present = PageRef::page_only("present");
        assert!(ctx.page_exists(&present));

        write!(ctx, "raw").expect("writing to HTML context should succeed");
        ctx.push_raw('!');
        ctx.push_raw_str(" ");
        ctx.push_escaped("<tag>");
        ctx.add_style(".collected{color:red}".to_owned());

        let output = HtmlOutput::from(ctx);
        assert_eq!(output.body, "raw! &lt;tag&gt;");
        assert_eq!(output.styles, vec![".collected{color:red}".to_owned()]);
    }

    #[test]
    fn html_context_bounds_initial_body_capacity_from_source_length() {
        let info = PageInfo::dummy();
        let handle = Handle;
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let elements = [];
        let footnotes = [];
        let bibliographies = BibliographyList::new();
        let mut ctx = HtmlContext::new(
            &info,
            &handle,
            &settings,
            &elements,
            &footnotes,
            &bibliographies,
            MAX_BODY_CAPACITY * 8,
        );

        assert_eq!(ctx.buffer().capacity(), MAX_BODY_CAPACITY);
    }

    #[test]
    fn html_output_shrinks_sparse_render_body_capacity() {
        let info = PageInfo::dummy();
        let mut ctx = context(&info);
        ctx.push_raw_str("tiny");
        ctx.buffer().reserve(1024 * 1024);

        let output = HtmlOutput::from(ctx);
        assert_eq!(output.body, "tiny");
        assert!(output.body.capacity() < 1024 * 1024);
    }

    #[test]
    fn html_context_replays_cached_table_of_contents_inner_html() {
        let info = PageInfo::dummy();
        let mut ctx = context(&info);

        ctx.push_raw_str("before");
        ctx.push_cached_table_of_contents(|ctx| ctx.push_raw_str("<ul><li>A</li></ul>"));
        ctx.push_raw_str("middle");
        ctx.push_cached_table_of_contents(|ctx| ctx.push_raw_str("different"));
        ctx.push_raw_str("after");

        let output = HtmlOutput::from(ctx);
        assert_eq!(
            output.body,
            "before<ul><li>A</li></ul>middle<ul><li>A</li></ul>after"
        );
    }

    #[test]
    fn html_context_replays_cached_empty_table_of_contents() {
        let info = PageInfo::dummy();
        let mut ctx = context(&info);

        ctx.push_cached_table_of_contents(|_| {});
        ctx.push_raw_str("body");
        ctx.push_cached_table_of_contents(|ctx| ctx.push_raw_str("different"));

        let output = HtmlOutput::from(ctx);
        assert_eq!(output.body, "body");
    }
}

#[cfg(test)]
mod targeted_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn context_debug_and_preserving_nul_helpers_are_covered() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
        let elements: [Element<'static>; 0] = [];
        let footnotes: [Vec<Element<'static>>; 0] = [];
        let bibliographies = BibliographyList::new();
        let handle = Handle;
        let mut ctx = HtmlContext::new(
            &page_info,
            &handle,
            &settings,
            &elements,
            &footnotes,
            &bibliographies,
            0,
        );
        let debug = format!("{ctx:?}");
        assert!(debug.contains("HtmlContext"));
        ctx.push_escaped_preserving_nul("a\0b");
        ctx.push_escaped_wikidot_attribute_preserving_nul("a\0b");
        ctx.push_escaped_text_preserving_nul("c\0d<");
        ctx.push_raw('x');
        let output = HtmlOutput::from(ctx);
        assert!(output.body.contains("a\0b"));
        assert!(output.body.contains("c\0d&lt;"));
    }
}
