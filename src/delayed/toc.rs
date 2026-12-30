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
        for item in items.iter_mut() {
            match item {
                ListItem::Elements { elements, .. } => {
                    if let Some(replacement) = labels.get(current)
                        && let Some(text) = elements.iter_mut().find_map(|element| {
                            let Element::Link {
                                ltype: LinkType::TableOfContents,
                                label,
                                ..
                            } = element
                            else {
                                return None;
                            };
                            match label.as_mut() {
                                LinkLabel::Text(text) => Some(text),
                                _ => None,
                            }
                        })
                    {
                        *text = Cow::Owned(replacement.clone());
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
        let delayed_heading = Element::Container(Box::new(Container::new(
            ContainerType::Header(Heading {
                level: HeadingLevel::One,
                has_toc: true,
            }),
            vec![Element::Delayed(DelayedElement::active(
                SlotId::new(1),
                GeneratedKind::PageLink,
            ))],
            AttributeMap::new(),
        )));
        let tree = SyntaxTree {
            elements: vec![Element::Footnote(2.into())],
            footnotes: vec![vec![text!("first")], vec![delayed_heading]],
            ..SyntaxTree::default()
        };

        assert_eq!(entry_indices(&tree), vec![0]);
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_toc_tests {
    use super::*;
    use crate::tree::{
        AttributeMap, Container, Element, Heading, HeadingLevel, LinkLabel, LinkLocation,
        LinkType, ListItem, ListType,
    };

    fn list(items: Vec<ListItem<'static>>) -> Element<'static> {
        Element::List {
            ltype: ListType::Bullet,
            items: Box::new(items),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }
    }

    #[test]
    fn heading_visits_and_toc_label_replacement_cover_sub_lists() {
        let mut attributes = AttributeMap::new();
        attributes.insert_raw(cow!("id"), cow!("toc1"));
        let heading = Element::Container(Box::new(Container::new(
            ContainerType::Header(Heading {
                level: HeadingLevel::One,
                has_toc: false,
            }),
            vec![Element::Text(cow!("heading"))],
            attributes,
        )));
        let mut visited = 0usize;
        visit_headings(&[heading], &[], &mut |_| visited += 1);
        assert_eq!(visited, 1);

        let nested_item = ListItem::Elements {
            elements: Box::new(vec![
                Element::Text(cow!("non-link")),
                Element::Link {
                    ltype: LinkType::TableOfContents,
                    link: Box::new(LinkLocation::Url(cow!("#toc"))),
                    label: Box::new(LinkLabel::Text(cow!("old"))),
                    target: None,
                },
            ]),
            attributes: AttributeMap::new(),
        };
        let nested_list = list(vec![nested_item]);
        let mut toc = vec![
            Element::Text(cow!("skip")),
            list(vec![
                ListItem::Elements {
                    elements: Box::new(vec![
                        Element::Text(cow!("other")),
                        Element::Link {
                            ltype: LinkType::TableOfContents,
                            link: Box::new(LinkLocation::Url(cow!("#toc"))),
                            label: Box::new(LinkLabel::Text(cow!("first"))),
                            target: None,
                        },
                    ]),
                    attributes: AttributeMap::new(),
                },
                ListItem::SubList {
                    element: Box::new(nested_list),
                },
            ]),
        ];
        let labels = BTreeMap::from([
            (0usize, "new-first".to_owned()),
            (1usize, "new-nested".to_owned()),
        ]);
        let mut current = 0usize;
        replace_labels(&mut toc, &labels, &mut current);
        assert_eq!(current, 2);
        let debug = format!("{toc:?}");
        assert!(debug.contains("new-first"), "{debug}");
        assert!(debug.contains("new-nested"), "{debug}");
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_toc_branch_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::{
        AttributeMap, Container, Element, Heading, HeadingLevel, LinkLabel, LinkLocation,
        LinkType, ListItem, ListType,
    };

    fn heading(has_toc: bool, elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Header(Heading {
                level: HeadingLevel::One,
                has_toc,
            }),
            elements,
            AttributeMap::new(),
        )))
    }

    #[test]
    fn toc_visitors_cover_non_delayed_headings_and_missing_footnotes() {
        let plain = heading(true, vec![Element::Text(Cow::Borrowed("plain"))]);
        let mut visited = 0usize;
        visit_headings(&[plain], &[], &mut |_| visited += 1);
        assert_eq!(visited, 1);
        let tree = SyntaxTree {
            elements: vec![Element::Footnote(1.into())],
            footnotes: Vec::new(),
            ..SyntaxTree::default()
        };
        assert!(entry_indices(&tree).is_empty());

        let delayed_heading =
            heading(true, vec![Element::Text(Cow::Borrowed("delayed"))]);
        let plain_heading = heading(true, vec![Element::Text(Cow::Borrowed("p"))]);
        let toc_item = ListItem::Elements {
            elements: Box::new(vec![
                Element::Text(Cow::Borrowed("x")),
                Element::Link {
                    ltype: LinkType::TableOfContents,
                    link: Box::new(LinkLocation::Url(Cow::Borrowed("#toc"))),
                    label: Box::new(LinkLabel::Text(Cow::Borrowed("old"))),
                    target: None,
                },
            ]),
            attributes: AttributeMap::new(),
        };
        let mut tree = SyntaxTree {
            elements: vec![plain_heading, delayed_heading],
            table_of_contents: vec![Element::List {
                ltype: ListType::Bullet,
                items: Box::new(vec![
                    toc_item,
                    ListItem::Elements {
                        elements: Box::new(vec![Element::Link {
                            ltype: LinkType::TableOfContents,
                            link: Box::new(LinkLocation::Url(Cow::Borrowed("#toc"))),
                            label: Box::new(LinkLabel::Text(Cow::Borrowed("old2"))),
                            target: None,
                        }]),
                        attributes: AttributeMap::new(),
                    },
                ]),
                attributes: AttributeMap::new(),
                wikidot_explicit_block: false,
                wikidot_marker_head_spawn: false,
                wikidot_unclosed: false,
            }],
            ..SyntaxTree::default()
        };
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        bind_labels(
            &mut tree,
            &[1],
            &page_info,
            &settings,
            &crate::render::SHARED_HANDLE,
        );
        let debug = format!("{:?}", tree.table_of_contents);
        assert!(debug.contains("delayed"), "{debug}");

        let plain = SyntaxTree {
            elements: vec![heading(true, vec![Element::Text(Cow::Borrowed("plain"))])],
            ..SyntaxTree::default()
        };
        assert!(entry_indices(&plain).is_empty());
    }
}
