use super::{
    AttributeMap, CodeBlock, Element, Embed, EmbedVideo, Gallery, ImageElement,
    LinkLocation, LinkType, SocialButtons, SyntaxTree, TabViewItem,
};
use std::num::NonZeroUsize;

/// A resource present in a syntax tree. Discovery borrows authored data without resolving it.
#[derive(Debug, Clone, Copy)]
pub enum ResourceRef<'a> {
    Embed(&'a Embed<'a>),
    EmbedVideo(&'a EmbedVideo<'a>),
    Html {
        index: Option<NonZeroUsize>,
        contents: &'a str,
        attributes: &'a AttributeMap<'a>,
    },
    Iframe {
        url: &'a str,
        source: Option<&'a str>,
        attributes: &'a AttributeMap<'a>,
    },
    FileLink(&'a str),
    Image(&'a ImageElement<'a>),
    Link {
        location: &'a LinkLocation<'a>,
        kind: LinkType,
    },
    AnchorHref(&'a str),
    Gallery(&'a Gallery<'a>),
    Social(&'a SocialButtons),
    Code(&'a CodeBlock<'a>),
    TabView(&'a [TabViewItem<'a>]),
}

impl SyntaxTree<'_> {
    /// Discovers resources in document elements, footnotes and bibliography entries, in tree order.
    pub fn resources(&self) -> Vec<ResourceRef<'_>> {
        let roots = std::iter::once(self.elements.as_slice())
            .chain(self.footnotes.iter().map(Vec::as_slice))
            .chain(self.bibliographies.slice().iter().flat_map(|bibliography| {
                bibliography
                    .slice()
                    .iter()
                    .map(|(_, elements)| elements.as_slice())
            }));

        let mut resources = Vec::new();
        let mut pending = Vec::new();
        for elements in roots {
            pending.extend(elements.iter().rev());
            while let Some(element) = pending.pop() {
                if let Some(resource) = element_resource(element) {
                    resources.push(resource);
                }
                let children_start = pending.len();
                if let Element::Code(block) = element {
                    pending.extend(&block.wikidot_block_open_elements);
                } else {
                    element.visit_child_slices(|children| pending.extend(children));
                }
                pending[children_start..].reverse();
            }
        }
        resources
    }

    /// Discovers all galleries in this tree, including nested elements.
    pub fn galleries(&self) -> Vec<&Gallery<'_>> {
        self.resources()
            .into_iter()
            .filter_map(|resource| match resource {
                ResourceRef::Gallery(gallery) => Some(gallery),
                _ => None,
            })
            .collect()
    }

    /// Discovers all embeds, including legacy audio and video candidates.
    pub fn embeds(&self) -> Vec<&Embed<'_>> {
        self.resources()
            .into_iter()
            .filter_map(|resource| match resource {
                ResourceRef::Embed(embed) => Some(embed),
                _ => None,
            })
            .collect()
    }
}

fn element_resource<'a>(element: &'a Element<'a>) -> Option<ResourceRef<'a>> {
    Some(match element {
        Element::Embed(embed) => ResourceRef::Embed(embed),
        Element::EmbedVideo(video) => ResourceRef::EmbedVideo(video),
        Element::Html {
            index,
            contents,
            attributes,
        } => ResourceRef::Html {
            index: *index,
            contents,
            attributes,
        },
        Element::Iframe {
            url,
            source,
            attributes,
        } => ResourceRef::Iframe {
            url,
            source: source.as_deref().map(AsRef::as_ref),
            attributes,
        },
        Element::FileLink { file, .. } => ResourceRef::FileLink(file),
        Element::Image(image) => ResourceRef::Image(image),
        Element::Link { link, ltype, .. } => ResourceRef::Link {
            location: link,
            kind: *ltype,
        },
        Element::Anchor { attributes, .. } => {
            ResourceRef::AnchorHref(attributes.get().get("href")?)
        }
        Element::Gallery(gallery) => ResourceRef::Gallery(gallery),
        Element::SocialButtons(social) => ResourceRef::Social(social),
        Element::TabView(items) => ResourceRef::TabView(items),
        Element::Code(code) => ResourceRef::Code(code),
        _ => return None,
    })
}
