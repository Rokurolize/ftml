use super::elements_contain_delayed;
use crate::tree::{ContainerType, Element, SyntaxTree};

#[cfg(feature = "html")]
use crate::tree::ListItem;

#[cfg(feature = "html")]
use crate::data::PageInfo;
#[cfg(feature = "html")]
use crate::render::UserInfoResolver;
#[cfg(feature = "html")]
use crate::render::text::TextRender;
#[cfg(feature = "html")]
use crate::settings::WikitextSettings;
#[cfg(feature = "html")]
use crate::tree::{LinkLabel, LinkType};
#[cfg(feature = "html")]
use std::borrow::Cow;
#[cfg(feature = "html")]
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn entry_indices(tree: &SyntaxTree<'_>) -> Vec<usize> {
    let mut delayed = Vec::new();
    let mut entry_index = 0usize;
    visit_headings(&tree.elements, &tree.footnotes, &mut |elements| {
        if elements_contain_delayed(elements) {
            delayed.push(entry_index);
        }
        entry_index += 1;
    });
    delayed
}

fn visit_headings<'a, 't>(
    elements: &'a [Element<'t>],
    footnotes: &'a [Vec<Element<'t>>],
    visitor: &mut impl FnMut(&'a [Element<'t>]),
) {
    for element in elements {
        if let Element::Container(container) = element
            && matches!(
                container.ctype(),
                ContainerType::Header(heading)
                    if heading.has_toc
                        || container
                            .attributes()
                            .get()
                            .get("id")
                            .is_some_and(|id| id.starts_with("toc"))
            )
        {
            visitor(container.elements());
        }
        if let Element::Footnote(reference) = element {
            if let Some(contents) = reference
                .index
                .checked_sub(1)
                .and_then(|index| footnotes.get(index))
            {
                visit_headings(contents, footnotes, visitor);
            }
        } else {
            element.visit_child_slices(|children| {
                visit_headings(children, footnotes, visitor);
            });
        }
    }
}

#[cfg(feature = "html")]
pub(super) fn bind_labels(
    tree: &mut SyntaxTree<'static>,
    delayed_entries: &[usize],
    page_info: &PageInfo,
    settings: &WikitextSettings,
    user_info: &dyn UserInfoResolver,
) {
    if delayed_entries.is_empty() {
        return;
    }

    let targets = delayed_entries.iter().copied().collect::<BTreeSet<_>>();
    let mut labels = BTreeMap::new();
    let mut entry_index = 0usize;
    visit_headings(&tree.elements, &tree.footnotes, &mut |elements| {
        if targets.contains(&entry_index) {
            labels.insert(
                entry_index,
                TextRender.render_partial_title_with_user_info(
                    elements, page_info, settings, 0, user_info,
                ),
            );
        }
        entry_index += 1;
    });
    debug_assert_eq!(labels.len(), delayed_entries.len());

    let mut current = 0usize;
    replace_labels(&mut tree.table_of_contents, &labels, &mut current);
}

#[cfg(feature = "html")]
fn replace_labels(
    elements: &mut [Element<'static>],
    labels: &BTreeMap<usize, String>,
    current: &mut usize,
) {
    for element in elements {
        let Element::List { items, .. } = element else {
            continue;
        };
        for item in items {
            match item {
                ListItem::Elements { elements, .. } => {
                    if let Some(label) = labels.get(current)
                        && let Some(LinkLabel::Text(text)) =
                            elements.iter_mut().find_map(|element| {
                                let Element::Link {
                                    ltype: LinkType::TableOfContents,
                                    label,
                                    ..
                                } = element
                                else {
                                    return None;
                                };
                                Some(label)
                            })
                    {
                        *text = Cow::Owned(label.clone());
                    }
                    *current += 1;
                }
                ListItem::SubList { element } => {
                    replace_labels(
                        std::slice::from_mut(element.as_mut()),
                        labels,
                        current,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::delayed::{DelayedElement, GeneratedKind, SlotId};
    use crate::tree::{AttributeMap, Container, Heading, HeadingLevel};

    #[test]
    fn delayed_toc_uses_the_registered_footnote_index() {
        let delayed_heading = Element::Container(Container::new(
            ContainerType::Header(Heading {
                level: HeadingLevel::One,
                has_toc: true,
            }),
            vec![Element::Delayed(DelayedElement::active(
                SlotId::new(1),
                GeneratedKind::PageLink,
            ))],
            AttributeMap::new(),
        ));
        let tree = SyntaxTree {
            elements: vec![Element::Footnote(2.into())],
            footnotes: vec![vec![text!("first")], vec![delayed_heading]],
            ..SyntaxTree::default()
        };

        assert_eq!(entry_indices(&tree), vec![0]);
    }
}
