use crate::tree::{AttributeMap, FileSource, ImageSize, LinkLocation, LinkType};
use std::num::NonZeroUsize;

/// An authored URL or attachment request before layout-specific URL generation.
#[derive(Debug, Clone, Copy)]
pub enum ResourceUrl<'a> {
    FileLink(&'a str),
    Image(&'a FileSource<'a>),
    AttachmentImage {
        file: &'a str,
        page: Option<&'a str>,
        size: Option<ImageSize>,
    },
    Link {
        location: &'a LinkLocation<'a>,
        kind: LinkType,
    },
}

/// The caller's decision for a URL. A missing snapshot can defer to the standalone behavior.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlPolicyOutcome {
    Default,
    Deny,
    Replace(String),
}

impl From<Option<String>> for UrlPolicyOutcome {
    fn from(replacement: Option<String>) -> Self {
        replacement.map_or(Self::Default, Self::Replace)
    }
}

/// The caller's decision for an image with separate display and original-file URLs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachmentPolicyOutcome {
    Default,
    Deny,
    Replace { display: String, original: String },
}

/// Stable occurrence information for one social module during HTML rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SocialRenderContext<'a> {
    pub index: usize,
    pub id: &'a str,
}

/// One authorized gallery item, in the order selected by the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedGalleryItem {
    pub href: String,
    pub image_url: String,
    pub alt: String,
    pub target_blank: bool,
}

/// An authored iframe before layout-specific attribute rendering.
#[derive(Debug, Clone, Copy)]
pub struct IframeResource<'a> {
    pub url: &'a str,
    pub source: Option<&'a str>,
    pub attributes: &'a AttributeMap<'a>,
}

/// A stored HTML block and its one-based storage position, if known.
#[derive(Debug, Clone, Copy)]
pub struct HtmlBlockResource<'a> {
    pub index: Option<NonZeroUsize>,
    pub contents: &'a str,
    pub attributes: &'a AttributeMap<'a>,
    pub code_placeholder_offsets: &'a [usize],
}

/// Caller-selected output for an authored HTML block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HtmlBlockOutput {
    Default,
    Hosted(String),
    Direct(DirectIframe),
    Isolated { srcdoc: String },
    Suppress,
}

/// Attributes of a caller-approved iframe in output order. A missing value denotes a bare attribute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectIframe {
    pub src: Option<String>,
    pub attributes: Vec<(String, Option<String>)>,
}
