use crate::parsing::inline_scope::visit_children_mut;
use crate::tree::{
    AttributeMap, Container, ContainerType, Element, Heading,
    WIKIDOT_HEADING_BARRIER_MARKER, WIKIDOT_HEADING_REOPEN_MARKER,
};
use std::borrow::Cow;

pub(crate) const WIKIDOT_EMPTY_TOC_HEADING_MARKER: &str =
    "data-ftml-wikidot-empty-toc-heading";

#[derive(Default)]
struct WikidotHeadingTocState {
    toc_index: usize,
    shifted: bool,
}

pub(crate) fn normalize_wikidot_headings<'t>(elements: &mut Vec<Element<'t>>) {
    let mut state = WikidotHeadingTocState::default();
    normalize_wikidot_headings_with_state(elements, &mut state);
}

fn normalize_wikidot_headings_with_state<'t>(
    elements: &mut Vec<Element<'t>>,
    state: &mut WikidotHeadingTocState,
) {
    elements.retain_mut(|element| {
        if let Element::Container(container) = element
            && let ContainerType::Header(heading) = container.ctype()
        {
            if heading.has_toc {
                if container
                    .attributes()
                    .get()
                    .contains_key(WIKIDOT_EMPTY_TOC_HEADING_MARKER)
                {
                    state.toc_index += 1;
                    state.shifted = true;
                    return false;
                }
                let toc_index = state.toc_index;
                state.toc_index += 1;
                if state.shifted && !container.attributes().get().contains_key("id") {
                    let mut attributes = container.attributes().clone();
                    attributes.insert("id", Cow::Owned(format!("toc{toc_index}")));
                    let children = std::mem::take(container.elements_mut());
                    *container = Container::new(
                        ContainerType::Header(Heading {
                            level: heading.level,
                            has_toc: false,
                        }),
                        children,
                        attributes,
                    );
                }
            } else if !container.attributes().get().contains_key("id")
                && !container
                    .attributes()
                    .get()
                    .contains_key(WIKIDOT_HEADING_REOPEN_MARKER)
                && !container
                    .attributes()
                    .get()
                    .contains_key(WIKIDOT_HEADING_BARRIER_MARKER)
                && heading_elements_are_empty(container.elements())
            {
                return false;
            }
        }
        visit_children_mut(element, &mut |children| {
            normalize_wikidot_headings_with_state(children, state);
        });
        true
    });
}

fn heading_elements_are_empty(elements: &[Element<'_>]) -> bool {
    elements.iter().all(|element| match element {
        Element::Text(text) | Element::Raw(text) => text
            .chars()
            .all(|character| character.is_ascii_whitespace()),
        Element::Container(container) => {
            !has_tidy_anchor_attribute(container.attributes())
                && heading_elements_are_empty(container.elements())
        }
        Element::LineBreak => true,
        Element::Partial(partial) if partial.is_inline_format_control() => true,
        _ => false,
    })
}

fn has_tidy_anchor_attribute(attributes: &AttributeMap<'_>) -> bool {
    ["id", "name"].iter().any(|key| {
        attributes
            .get()
            .get(*key)
            .is_some_and(|value| !value.is_empty())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{AttributeMap, Container, Element, Heading, HeadingLevel};

    fn heading<'t>(
        level: HeadingLevel,
        has_toc: bool,
        elements: Vec<Element<'t>>,
    ) -> Element<'t> {
        Element::Container(Container::new(
            ContainerType::Header(Heading { level, has_toc }),
            elements,
            AttributeMap::new(),
        ))
    }

    fn span<'t>(elements: Vec<Element<'t>>, attributes: AttributeMap<'t>) -> Element<'t> {
        Element::Container(Container::new(ContainerType::Span, elements, attributes))
    }

    #[test]
    fn empty_wikidot_no_toc_headings_are_removed_after_inline_normalization() {
        let mut elements = vec![
            heading(
                HeadingLevel::One,
                false,
                vec![span(Vec::new(), AttributeMap::new())],
            ),
            heading(HeadingLevel::Two, true, Vec::new()),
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

    #[test]
    fn tidy_visible_no_toc_headings_survive_normalization() {
        let mut anchored = AttributeMap::new();
        anchored.insert("id", cow!("anchored"));
        let mut classed = AttributeMap::new();
        classed.insert("class", cow!("styled"));

        let mut elements = vec![
            heading(
                HeadingLevel::One,
                false,
                vec![Element::Text(cow!("\u{a0}"))],
            ),
            heading(
                HeadingLevel::Two,
                false,
                vec![Element::Text(cow!("\u{2003}\u{2003}"))],
            ),
            heading(HeadingLevel::Three, false, vec![span(Vec::new(), anchored)]),
            heading(HeadingLevel::Four, false, vec![span(Vec::new(), classed)]),
            heading(
                HeadingLevel::Five,
                false,
                vec![Element::Text(cow!(" ")), Element::Text(cow!("\u{00a0}"))],
            ),
        ];

        normalize_wikidot_headings(&mut elements);

        assert_eq!(elements.len(), 4);
        assert!(matches!(
            &elements[0],
            Element::Container(container)
                if matches!(container.ctype(), ContainerType::Header(Heading { level: HeadingLevel::One, .. }))
        ));
        assert!(matches!(
            &elements[1],
            Element::Container(container)
                if matches!(container.ctype(), ContainerType::Header(Heading { level: HeadingLevel::Two, .. }))
        ));
        assert!(matches!(
            &elements[2],
            Element::Container(container)
                if matches!(container.ctype(), ContainerType::Header(Heading { level: HeadingLevel::Three, .. }))
        ));
        assert!(matches!(
            &elements[3],
            Element::Container(container)
                if matches!(container.ctype(), ContainerType::Header(Heading { level: HeadingLevel::Five, .. }))
        ));
    }
}
