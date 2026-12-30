use crate::data::PageInfo;
use crate::parsing::inline_scope::visit_children_mut;
use crate::preproc::typography::WIKIDOT_TYPOGRAPHY_NBSP_SENTINEL;
use crate::render::UserInfoResolver;
use crate::render::text::{TextRender, TitleRefs};
use crate::settings::WikitextSettings;
use crate::tree::{BibliographyList, Element, PartialElement};
use std::borrow::Cow;
use std::collections::HashMap;
use std::num::NonZeroUsize;

const LABEL_BOUNDARY: char = '\u{ffff}';
pub(crate) const WIKIDOT_TOC_RAW_SPACE_MARKER: char = '\u{E011}';
pub(crate) const WIKIDOT_TOC_TYPOGRAPHY_NBSP_MARKER: char = '\u{E012}';

#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub(crate) struct RawTocEntry<'t> {
    pub elements: Vec<Element<'t>>,
    pub delayed: bool,
}

#[derive(serde::Serialize, serde::Deserialize, Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct TocRegistry<'t> {
    pub entries: Vec<(usize, String)>,
    pub raw: Vec<RawTocEntry<'t>>,
}

pub(crate) fn derive_labels<'t>(
    mut raw: Vec<RawTocEntry<'t>>,
    depths: &mut [(usize, String)],
    page_info: &PageInfo,
    settings: &WikitextSettings,
    user_info: &dyn UserInfoResolver,
    equation_numbers: &HashMap<String, NonZeroUsize>,
    bibliographies: &BibliographyList<'t>,
) {
    if !settings.layout.legacy() || raw.is_empty() || raw.len() != depths.len() {
        return;
    }

    for entry in &mut raw {
        if !entry.delayed {
            materialize_stray_scope_closers(&mut entry.elements);
            preserve_wikidot_toc_entities(&mut entry.elements);
        }
    }

    let mut combined = Vec::new();
    for (index, entry) in raw.iter().enumerate() {
        if index > 0 {
            combined.push(Element::Text(Cow::Borrowed("\u{ffff}")));
        }
        if entry.delayed {
            combined.push(Element::Text(Cow::Borrowed("")));
        } else {
            combined.extend(entry.elements.iter().cloned());
        }
    }

    crate::parsing::inline_format::normalize_wikidot_inline_formats(&mut combined);
    let rendered = TextRender.render_partial_title_with_refs(
        &combined,
        page_info,
        settings,
        0,
        user_info,
        TitleRefs {
            equation_numbers,
            bibliographies,
        },
    );
    let pieces = rendered.split(LABEL_BOUNDARY).collect::<Vec<_>>();
    if pieces.len() != raw.len() {
        return;
    }

    for (((_, name), piece), entry) in depths.iter_mut().zip(pieces).zip(&raw) {
        if !entry.delayed && !entry.elements.is_empty() {
            *name = piece.trim().to_owned();
        }
    }
}

fn materialize_stray_scope_closers<'t>(elements: &mut Vec<Element<'t>>) {
    let mut spans = 0usize;
    let mut sizes = 0usize;
    let mut anchors = 0usize;
    let mut output = Vec::with_capacity(elements.len());
    for mut element in elements.drain(..) {
        match element {
            Element::Partial(PartialElement::InlineSpanOpen(..)) => {
                spans += 1;
                output.push(element);
            }
            Element::Partial(PartialElement::InlineSpanClose(ref source)) => {
                if spans == 0 {
                    output.push(Element::Text(source.as_ref().clone()));
                } else {
                    spans -= 1;
                    output.push(element);
                }
            }
            Element::Partial(PartialElement::InlineSizeOpen(..)) => {
                sizes += 1;
                output.push(element);
            }
            Element::Partial(PartialElement::InlineSizeClose(ref source)) => {
                if sizes == 0 {
                    output.push(Element::Text(source.as_ref().clone()));
                } else {
                    sizes -= 1;
                    output.push(element);
                }
            }
            Element::Partial(PartialElement::InlineAnchorOpen(..)) => {
                anchors += 1;
                output.push(element);
            }
            Element::Partial(PartialElement::InlineAnchorClose(ref source)) => {
                if anchors == 0 {
                    output.push(Element::Text(source.as_ref().clone()));
                } else {
                    anchors -= 1;
                    output.push(element);
                }
            }
            _ => {
                visit_children_mut(&mut element, &mut |children| {
                    materialize_stray_scope_closers(children);
                });
                output.push(element);
            }
        }
    }
    *elements = output;
}

fn preserve_wikidot_toc_entities<'t>(elements: &mut Vec<Element<'t>>) {
    for element in elements.iter_mut() {
        match element {
            Element::Raw(text) | Element::AngleRaw(text) => {
                if text.contains(' ') {
                    *text = Cow::Owned(
                        text.replace(' ', &WIKIDOT_TOC_RAW_SPACE_MARKER.to_string()),
                    );
                }
            }
            Element::Text(text) | Element::LiteralText(text) => {
                if text.contains(WIKIDOT_TYPOGRAPHY_NBSP_SENTINEL) {
                    *text = Cow::Owned(text.replace(
                        WIKIDOT_TYPOGRAPHY_NBSP_SENTINEL,
                        &WIKIDOT_TOC_TYPOGRAPHY_NBSP_MARKER.to_string(),
                    ));
                }
            }
            _ => {
                visit_children_mut(element, &mut preserve_wikidot_toc_entities);
            }
        }
    }
}

#[cfg(test)]
mod targeted_toc_label_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::SHARED_HANDLE;
    use crate::settings::{WikitextMode, WikitextSettings};
    use std::collections::HashMap;

    #[test]
    fn derive_labels_boundary_mismatch_returns_early() {
        let raw = vec![RawTocEntry {
            elements: vec![Element::Text(Cow::Borrowed("\u{ffff}"))],
            delayed: false,
        }];
        let mut depths = vec![(1, String::new())];
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let equations = HashMap::new();
        let bibliographies = BibliographyList::new();
        derive_labels(
            raw,
            &mut depths,
            &page_info,
            &settings,
            &SHARED_HANDLE,
            &equations,
            &bibliographies,
        );
        assert!(depths[0].1.is_empty());
    }
}
