/*
 * lib.rs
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

//! A library to parse Wikidot text and produce an abstract syntax tree (AST).
//!
//! This library aims to be a replacement of Wikidot's Text_Wiki
//! parser, which is presently a loose group of regular expressions
//! (with irregular Perl extensions). The aim is to provide an AST
//! while also maintaining the flexibility and lax parsing that
//! Wikidot permits.
//!
//! The overall flow is the following:
//!
//! * Run "messy" includer (legacy Wikidot)
//! * Run preprocessor
//! * Run tokenizer
//! * Run parser
//! * Run renderer
//!
//! See the [README] for a complete example and for ways to call the
//! library from other languages.
//!
//! Each step of the flow makes extensive use of Rust's
//! borrowing capabilities, ensuring that as few allocations
//! are performed as possible. Any strings which are unmodified
//! are passed by reference. Despite this, all of the exported
//! structures are both serializable and deserializable via
//! [`serde`].
//!
//! Rendering is performed by the trait [`Render`].
//! There are two main implementations of note,
//! [`TextRender`] and [`HtmlRender`], which render to
//! plain text and full HTML respectively.
//!
//! # Features
//! Both features are enabled by default:
//!
//! * `html` adds [`HtmlRender`].
//! * `mathml` pulls in the `latex2mathml` library, which renders
//!   LaTeX blocks using MathML. It implies `html`.
//!
//! # Targets
//! The library supports being compiled into WebAssembly
//! (target `wasm32-unknown-unknown`), which adds the `wasm` module of
//! JavaScript bindings. Building them with [`wasm-pack`] needs a small
//! wrapper crate, described in the [README].
//!
//! # Bugs
//! If you discover any bugs or have any feature requests,
//! you can submit them via our Atlassian helpdesk [here](https://scuttle.atlassian.net/servicedesk/customer/portal/2).
//!
//! Alternatively, you can [get in touch with Wikijump developers directly](https://github.com/scpwiki/wikijump#readme).
//!
//! [README]: https://github.com/Rokurolize/ftml#using-ftml-from-another-project
//! [`Render`]: ./render/trait.Render.html
//! [`TextRender`]: ./render/text/struct.TextRender.html
//! [`HtmlRender`]: ./render/html/struct.HtmlRender.html
//! [`serde`]: https://docs.rs/serde
//! [`wasm-pack`]: https://rustwasm.github.io/docs/wasm-pack/

#[cfg(all(doctest, feature = "html"))]
#[doc = include_str!("../README.md")]
mod readme {}

#[macro_use]
extern crate ftml_core;

#[macro_use]
extern crate cfg_if;

#[macro_use]
extern crate enum_map;

#[macro_use]
extern crate log;

#[macro_use]
extern crate maplit;

#[macro_use]
extern crate serde;

#[macro_use]
extern crate serde_repr;

#[macro_use]
extern crate str_macro;

#[cfg(test)]
mod test;

#[cfg(test)]
mod block_end_closers;

#[cfg(test)]
mod block_end_probes;

#[cfg(test)]
mod compat_scan_probe;

#[macro_use]
mod macros;

pub use ftml_core::{
    id_prefix, next_index, non_empty_vec, utf16, wikidot_code, wikidot_literal,
    wikidot_raw_escape,
};
mod text;
mod url;

#[cfg(target_arch = "wasm32")]
pub mod wasm;

pub use ftml_core::wikidot_code::document as code;
pub use ftml_core::{data, layout, settings, work};
pub use ftml_includes as includes;
pub mod conditionals;
pub mod delayed;
pub mod info;
pub mod parsing;
pub mod preproc;
pub mod render;
pub mod tokenizer;
pub mod tree;

#[doc(hidden)]
pub use ftml_core::work::{
    input_bytes, reset_work, work_units, work_within_linear_bound,
    work_within_quadratic_bound,
};

pub use self::parsing::{parse, parse_owned, preprocess_and_parse};
pub use self::preproc::{
    WikidotParserFunctionOptions, WikidotZeroOperatorPolicy, preprocess,
    preprocess_for_layout, preprocess_for_layout_with_html_blocks,
    resolve_wikidot_parser_functions, resolve_wikidot_parser_functions_with_options,
};
pub use self::tokenizer::{
    HostFragmentSpan, HostFragmentSpanError, Tokenization, tokenize,
};
pub use self::utf16::Utf16IndexMap;
pub use ftml_includes::{
    IncludeApplyError, IncludeOccurrence, IncludeScan, ScannedInclude, apply_includes,
    include, scan_includes,
};

pub mod prelude {
    pub use super::data::{PageInfo, ScoreValue};
    pub use super::includes::{
        IncludeScan, Includer, ScannedInclude, apply_includes, include, scan_includes,
    };
    pub use super::layout::Layout;
    pub use super::parsing::{ParseError, ParseResult, parse, parse_owned};
    #[cfg(feature = "html")]
    pub use super::render::{
        AttachmentPolicyOutcome, DirectIframe, HtmlBlockOutput, HtmlBlockResource,
        IframeResource, ResolvedGalleryItem, ResourceUrl, SocialRenderContext,
        UrlPolicyOutcome,
    };
    pub use super::render::{
        EmbedPolicyOutcome, HostFragmentOutcome, ModuleInvocationId, ModuleRenderContext,
        ModuleRenderOutcome, ModuleRenderer, PageExistenceResolver, Render, RenderHandle,
        ResourcePolicyResolver, UserInfoResolver,
    };
    #[cfg(feature = "html")]
    pub use super::render::{
        RenderSnapshot, SnapshotFileUrl, SnapshotModule, SnapshotPage,
        SnapshotRenderHandle,
    };
    pub use super::settings::{
        DEFAULT_INTERWIKI, EMPTY_INTERWIKI, InterwikiSettings, WIKIDOT_INTERWIKI,
        WikitextMode, WikitextSettings,
    };
    pub use super::tokenizer::{
        HostFragmentSpan, HostFragmentSpanError, Tokenization, tokenize,
    };
    pub use super::tree::{
        Element, HostFragment, HostFragmentPlacement, Module, ModuleInvocationRef,
        ResourceRef, SyntaxTree,
    };
    pub use super::{
        WikidotParserFunctionOptions, WikidotZeroOperatorPolicy, preprocess,
        resolve_wikidot_parser_functions, resolve_wikidot_parser_functions_with_options,
    };
}
