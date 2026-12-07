use crate::parsing::inline_scope::visit_children_mut;
use crate::tree::{ContainerType, Element};

pub(crate) fn normalize_wikidot_headings<'t>(elements: &mut Vec<Element<'t>>) {
    for element in elements.iter_mut() {
        visit_children_mut(element, &mut normalize_wikidot_headings);
    }
    elements.retain(|element| {
        !matches!(
            element,
            Element::Container(container)
                if matches!(container.ctype(), ContainerType::Header(heading) if !heading.has_toc)
                    && !container.attributes().get().contains_key(
                        crate::tree::WIKIDOT_HEADING_REOPEN_MARKER,
                    )
                    && !container.attributes().get().contains_key(
                        crate::tree::WIKIDOT_HEADING_BARRIER_MARKER,
                    )
                    && heading_elements_are_empty(container.elements())
        )
    });
}

fn heading_elements_are_empty(elements: &[Element<'_>]) -> bool {
    elements.iter().all(|element| match element {
        Element::Text(text) | Element::Raw(text) => text.chars().all(char::is_whitespace),
        Element::Container(container) => heading_elements_are_empty(container.elements()),
        Element::LineBreak => true,
        Element::Partial(partial) if partial.is_inline_format_control() => true,
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{AttributeMap, Container, Heading, HeadingLevel};

    #[test]
    fn empty_wikidot_no_toc_headings_are_removed_after_inline_normalization() {
        let mut elements = vec![
            Element::Container(Container::new(
                ContainerType::Header(Heading {
                    level: HeadingLevel::One,
                    has_toc: false,
                }),
                vec![Element::Container(Container::new(
                    ContainerType::Span,
                    Vec::new(),
                    AttributeMap::new(),
                ))],
                AttributeMap::new(),
            )),
            Element::Container(Container::new(
                ContainerType::Header(Heading {
                    level: HeadingLevel::Two,
                    has_toc: true,
                }),
                Vec::new(),
                AttributeMap::new(),
            )),
        ];

        normalize_wikidot_headings(&mut elements);

        assert_eq!(elements.len(), 1);
        let Element::Container(container) = &elements[0] else {
            panic!("expected an ordinary empty heading: {elements:#?}");
        };
        assert!(matches!(
            container.ctype(),
            ContainerType::Header(Heading { has_toc: true, .. })
        ));
    }
}
