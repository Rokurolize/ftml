use crate::parsing::inline_scope::visit_children_mut;
use crate::parsing::rule::impls::{
    is_wikidot_only_autolink_url, normalize_wikidot_color,
};
use crate::tree::{
    AnchorTarget, AttributeMap, Bibliography, ColorElement, Container, ContainerType,
    Element, InlineFormatKind, LinkLabel, LinkLocation, ListItem, PartialElement,
    TableType, WIKIDOT_CELL_EDGE_LEAD_MARKER, WIKIDOT_LIST_TAIL_LEAD_SPACE_MARKER,
    WikidotBlockCloseKind, WikidotBlockShell,
};
use std::borrow::Cow;
use std::mem;
use std::ops::Range;

const FORMAT_KIND_COUNT: usize = 8;
const MAX_NORMALIZATION_PASSES: usize =
    crate::parsing::parser::DEFAULT_MAX_RECURSION_DEPTH;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FormatKind {
    Bold,
    Italics,
    Underline,
    Strike,
    Subscript,
    Superscript,
    Monospace,
    Color,
}

impl FormatKind {
    const ALL: [Self; FORMAT_KIND_COUNT] = [
        Self::Bold,
        Self::Italics,
        Self::Underline,
        Self::Strike,
        Self::Subscript,
        Self::Superscript,
        Self::Monospace,
        Self::Color,
    ];

    const fn index(self) -> usize {
        match self {
            Self::Bold => 0,
            Self::Italics => 1,
            Self::Underline => 2,
            Self::Strike => 3,
            Self::Subscript => 4,
            Self::Superscript => 5,
            Self::Monospace => 6,
            Self::Color => 7,
        }
    }

    const fn close_marker(self) -> &'static str {
        match self {
            Self::Bold => "**",
            Self::Italics => "//",
            Self::Underline => "__",
            Self::Strike => "--",
            Self::Subscript => ",,",
            Self::Superscript => "^^",
            Self::Monospace => "}}",
            Self::Color => "##",
        }
    }

    const fn same_family_recovery(self) -> bool {
        matches!(
            self,
            Self::Bold
                | Self::Italics
                | Self::Underline
                | Self::Strike
                | Self::Subscript
                | Self::Superscript
        )
    }
}

#[derive(Clone, Debug)]
enum FormatShell<'t> {
    Container {
        kind: InlineFormatKind,
        ctype: ContainerType,
        attributes: AttributeMap<'t>,
    },
    Color {
        color: Cow<'t, str>,
        background: bool,
    },
}

impl<'t> FormatShell<'t> {
    fn from_inline_kind(kind: InlineFormatKind) -> Self {
        FormatShell::Container {
            kind,
            ctype: kind.container_type(),
            attributes: AttributeMap::new(),
        }
    }

    fn kind(&self) -> FormatKind {
        match self {
            FormatShell::Container { kind, .. } => format_kind_from_inline(*kind),
            FormatShell::Color { .. } => FormatKind::Color,
        }
    }

    fn wikidot_tag(&self) -> &'static str {
        match self.kind() {
            FormatKind::Bold => "strong",
            FormatKind::Italics => "em",
            FormatKind::Underline | FormatKind::Strike | FormatKind::Color => "span",
            FormatKind::Subscript => "sub",
            FormatKind::Superscript => "sup",
            FormatKind::Monospace => "tt",
        }
    }

    fn build(&self, elements: Vec<Element<'t>>) -> Element<'t> {
        match self {
            FormatShell::Container {
                ctype, attributes, ..
            } => Element::Container(Box::new(Container::new(
                *ctype,
                elements,
                attributes.clone(),
            ))),
            FormatShell::Color { color, background } => {
                Element::Color(Box::new(ColorElement {
                    color: color.clone(),
                    background: *background,
                    elements,
                    attributes: Default::default(),
                }))
            }
        }
    }

    fn from_element(element: &Element<'t>) -> Option<Self> {
        Self::from_element_parts(element).map(|(shell, _)| shell)
    }

    fn from_element_parts<'a>(
        element: &'a Element<'t>,
    ) -> Option<(Self, &'a [Element<'t>])> {
        match element {
            Element::Container(container) => {
                let kind = kind_from_container(container.ctype())?;
                Some((
                    FormatShell::Container {
                        kind,
                        ctype: container.ctype(),
                        attributes: container.attributes().clone(),
                    },
                    container.elements(),
                ))
            }
            Element::Color(color) => {
                let ColorElement {
                    color,
                    background,
                    elements,
                    ..
                } = color.as_ref();
                Some((
                    FormatShell::Color {
                        color: color.clone(),
                        background: *background,
                    },
                    elements.as_slice(),
                ))
            }
            _ => None,
        }
    }

    fn into_parts(element: Element<'t>) -> Result<(Self, Vec<Element<'t>>), Element<'t>> {
        match element {
            Element::Container(container) => {
                let Some(kind) = kind_from_container(container.ctype()) else {
                    return Err(Element::Container(container));
                };
                let ctype = container.ctype();
                let attributes = container.attributes().clone();
                let elements = (*container).into();
                Ok((
                    FormatShell::Container {
                        kind,
                        ctype,
                        attributes,
                    },
                    elements,
                ))
            }
            Element::Color(color) => {
                let ColorElement {
                    color,
                    background,
                    elements,
                    ..
                } = *color;
                Ok((FormatShell::Color { color, background }, elements))
            }
            element => Err(element),
        }
    }
}

struct OuterCandidate<'t> {
    shell: FormatShell<'t>,
    opener_len: usize,
    literal_marker: &'static str,
}

pub(crate) fn normalize_wikidot_inline_formats(elements: &mut Vec<Element<'_>>) {
    normalize_sequence(elements);
    strip_wikidot_internal_sentinel(elements);
}

fn strip_wikidot_internal_sentinel(elements: &mut [Element<'_>]) {
    for element in elements.iter_mut() {
        match element {
            Element::Text(text) | Element::Raw(text) if text.contains('\u{1}') => {
                *text = Cow::Owned(text.replace('\u{1}', ""));
            }
            _ => {}
        }
        visit_children_mut(element, &mut |children| {
            strip_wikidot_internal_sentinel(children);
        });
    }
}

pub(crate) fn lower_wikidot_code_span_text(elements: &mut Vec<Element<'_>>) {
    for element in elements.iter_mut() {
        if let Element::LiteralText(text) = element
            && !text.contains('\u{a0}')
        {
            let value = mem::take(text);
            *element = Element::Text(value);
        }
        visit_children_mut(element, &mut lower_wikidot_code_span_text);
    }
}

fn normalize_sequence<'t>(elements: &mut Vec<Element<'t>>) {
    normalize_sequence_scoped(elements, false);
}

fn normalize_sequence_inside_monospace<'t>(elements: &mut Vec<Element<'t>>) {
    normalize_sequence_scoped(elements, true);
}

fn normalize_sequence_scoped<'t>(
    elements: &mut Vec<Element<'t>>,
    inside_monospace: bool,
) {
    if !elements.iter().any(is_format_event) {
        normalize_sequence_passes(elements, inside_monospace);
    }
    remove_forced_break_markers(elements);
    hoist_kept_leading_space_pass(elements);
    normalize_sequence_children(elements);
    unwrap_frame_cut_marker_paragraphs(elements);
    lower_dash_runs(elements);
    substitute_number_unit_spaces(elements);
    substitute_ellipses(elements);
}

pub(crate) const FORCED_BREAK_SPACE: &str = " \u{1f}";

fn remove_forced_break_markers<'t>(elements: &mut Vec<Element<'t>>) {
    elements.retain(|element| text(element) != Some(FORCED_BREAK_SPACE));
}

fn is_format_event(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Partial(
            PartialElement::InlineFormatOpen(_)
                | PartialElement::InlineFormatClose(_)
                | PartialElement::InlineColorOpen(..)
                | PartialElement::InlineColorClose
        )
    )
}

fn marker_only_paragraph_text<'t>(element: &Element<'t>) -> Option<Cow<'t, str>> {
    let Element::Container(paragraph) = element else {
        return None;
    };
    if paragraph.ctype() != ContainerType::Paragraph
        || !paragraph.attributes().get().is_empty()
    {
        return None;
    }
    let [Element::Text(text)] = paragraph.elements() else {
        return None;
    };
    matches!(text.as_ref(), "**" | "//" | "__" | "^^" | ",," | "{{" | "—")
        .then(|| text.clone())
}

fn is_rendered_frame_block(element: &Element<'_>) -> bool {
    match element {
        Element::Collapsible { .. } => true,
        Element::Container(container) => match container.ctype() {
            ContainerType::Div => {
                !container.attributes().get().is_empty()
                    || !container.elements().is_empty()
            }
            ContainerType::Note => true,
            _ => false,
        },
        _ => false,
    }
}

pub(crate) fn unwrap_frame_cut_marker_paragraphs(elements: &mut [Element<'_>]) {
    let mut index = 0;
    while index + 2 < elements.len() {
        let Some(marker) = marker_only_paragraph_text(&elements[index]) else {
            index += 1;
            continue;
        };
        let frame = is_rendered_frame_block(&elements[index + 1]);
        if !frame {
            index += 1;
            continue;
        }
        let closer = if marker == "{{" {
            "}}"
        } else {
            marker.as_ref()
        };
        let closed_after = matches!(
            &elements[index + 2],
            Element::Text(text) if text.as_ref() == closer
        );
        if closed_after {
            elements[index] = Element::Text(marker);
        }
        index += 1;
    }
}

/// A literal opener may live inside the paragraph that ends at an
/// explicit list (inline scope bodies such as `[[span]]`): the
/// paragraph's elements join the list's segment group so the repair
/// can pair the opener with a marker inside the items, exactly like
/// the preceding paragraph-safe run already joins. Runs before child
/// normalization, while a raw `--` still reads as a strike marker.
fn join_paragraph_tail_with_next_explicit_list<'t>(elements: &mut Vec<Element<'t>>) {
    for index in 0..elements.len().saturating_sub(1) {
        let (head, tail) = elements.split_at_mut(index + 1);
        let Element::Container(paragraph) = &mut head[index] else {
            continue;
        };
        if paragraph.ctype() != ContainerType::Paragraph
            || !matches!(
                tail.first(),
                Some(Element::List {
                    wikidot_explicit_block: true,
                    ..
                })
            )
        {
            continue;
        }
        if !stream_has_pairing_material(paragraph.elements()) {
            continue;
        }
        let mut segments: Vec<&mut Vec<Element<'t>>> = vec![paragraph.elements_mut()];
        segments.extend(segment_vecs_mut(&mut tail[0]));
        normalize_segments(&mut segments, 0);
    }
}

fn list_has_tail_lead_space(element: &mut Element<'_>) -> bool {
    let Element::List { attributes, .. } = element else {
        return false;
    };
    attributes
        .remove(WIKIDOT_LIST_TAIL_LEAD_SPACE_MARKER)
        .is_some()
}

/// Live pairs a literal marker across an explicit list and continues the pair
/// in the root run after the list: an opener inside an item closed by
/// `[[/ul]]d## e` styles the items and then the tail run up to the closer.
/// The list's segment group must therefore also see the run that follows it,
/// so join the list (and any further explicit list / paragraph-safe run chain)
/// into one normalization group.
fn join_explicit_list_with_following_run<'t>(elements: &mut Vec<Element<'t>>) {
    enum GroupPart<'t> {
        Run(Vec<Element<'t>>),
        List(Box<Element<'t>>),
    }

    let mut index = 0usize;
    while index < elements.len() {
        if !matches!(
            &elements[index],
            Element::List {
                wikidot_explicit_block: true,
                ..
            }
        ) {
            index += 1;
            continue;
        }
        let head_tail_lead_space = list_has_tail_lead_space(&mut elements[index]);
        let mut end = index + 1;
        while end < elements.len() {
            match &elements[end] {
                Element::LineBreaks(_) => break,
                Element::List {
                    wikidot_explicit_block: true,
                    ..
                } => end += 1,
                element if element.paragraph_safe() => end += 1,
                _ => break,
            }
        }
        if end == index + 1 {
            index += 1;
            continue;
        }
        if !stream_has_pairing_material(&elements[index + 1..end]) {
            index += 1;
            continue;
        }
        let chain: Vec<Element<'t>> = elements.drain(index..end).collect();
        let mut parts: Vec<GroupPart<'t>> = Vec::new();
        let mut pad_after_part: Option<usize> = None;
        for (position, mut element) in chain.into_iter().enumerate() {
            if matches!(
                element,
                Element::List {
                    wikidot_explicit_block: true,
                    ..
                }
            ) {
                let marked = if position == 0 {
                    head_tail_lead_space
                } else {
                    list_has_tail_lead_space(&mut element)
                };
                parts.push(GroupPart::List(Box::new(element)));
                if marked {
                    pad_after_part = Some(parts.len());
                }
            } else {
                match parts.last_mut() {
                    Some(GroupPart::Run(run)) => run.push(element),
                    _ => parts.push(GroupPart::Run(vec![element])),
                }
            }
        }
        let mut segments: Vec<&mut Vec<Element<'t>>> = Vec::new();
        let mut pad_segment: Option<usize> = None;
        let mut segment_count = 0usize;
        for (part_index, part) in parts.iter_mut().enumerate() {
            if pad_after_part == Some(part_index) {
                pad_segment = Some(segment_count);
            }
            match part {
                GroupPart::Run(run) => {
                    segments.push(run);
                    segment_count += 1;
                }
                GroupPart::List(list) => {
                    let before = segments.len();
                    segments.extend(segment_vecs_mut(list));
                    segment_count += segments.len() - before;
                }
            }
        }
        normalize_segments_with_tail_pad(&mut segments, 0, pad_segment);
        let mut rebuilt: Vec<Element<'t>> = Vec::new();
        for part in parts {
            match part {
                GroupPart::Run(run) => rebuilt.extend(run),
                GroupPart::List(list) => rebuilt.push(*list),
            }
        }
        let count = rebuilt.len();
        elements.splice(index..index, rebuilt);
        index += count;
    }
}

const RESUMED_MARKER_TEXTS: [&str; 9] =
    ["**", "//", "__", "--", ",,", "^^", "{{", "}}", "##"];

fn split_blockquote_crossed_paragraphs<'t>(elements: &mut Vec<Element<'t>>) {
    let mut rebuilt = Vec::with_capacity(elements.len());
    for element in mem::take(elements) {
        let is_paragraph = matches!(
            &element,
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
                    && container.attributes().get().is_empty()
        );
        if is_paragraph {
            match split_crossed_paragraph(&element) {
                Some(paragraphs) => rebuilt.extend(paragraphs),
                None => rebuilt.push(element),
            }
        } else {
            rebuilt.push(element);
        }
    }
    *elements = rebuilt;
}

fn split_crossed_paragraph<'t>(element: &Element<'t>) -> Option<Vec<Element<'t>>> {
    let Element::Container(paragraph) = element else {
        return None;
    };
    let children: Vec<Element<'t>> = paragraph.elements().to_vec();
    let mut segments: Vec<Vec<Element<'t>>> = vec![Vec::new()];
    let mut index = 0;
    let mut saw_boundary = false;
    while index < children.len() {
        match &children[index] {
            Element::LineBreak
                if matches!(children.get(index + 1), Some(Element::LineBreak)) =>
            {
                saw_boundary = true;
                segments.push(Vec::new());
                index += 2;
            }
            Element::LineBreaks(count) if count.get() >= 2 => {
                saw_boundary = true;
                segments.push(Vec::new());
                index += 1;
            }
            _ => {
                segments
                    .last_mut()
                    .expect("segment exists")
                    .push(children[index].clone());
                index += 1;
            }
        }
    }
    if !saw_boundary
        || segments.len() < 2
        || segments.iter().any(|segment| segment.is_empty())
    {
        return None;
    }
    if !segment_has_format_partial(&segments[0]) {
        return None;
    }
    if !segments[1..]
        .iter()
        .any(|segment| segment_has_literal_marker(segment))
    {
        return None;
    }
    if !segments
        .iter()
        .all(|segment| segment_partials_balanced(segment))
    {
        return None;
    }
    let mut paragraphs = Vec::with_capacity(segments.len());
    for (position, mut segment) in segments.into_iter().enumerate() {
        if position > 0 {
            deinject_resumed_segment_spaces(&mut segment);
            normalize_sequence_passes(&mut segment, false);
            normalize_sequence(&mut segment);
        }
        paragraphs.push(Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            segment,
            AttributeMap::new(),
        ))));
    }
    Some(paragraphs)
}

fn format_kind_slot(kind: InlineFormatKind) -> usize {
    match kind {
        InlineFormatKind::Bold => 0,
        InlineFormatKind::Italics => 1,
        InlineFormatKind::Underline => 2,
        InlineFormatKind::Strikethrough => 3,
        InlineFormatKind::Subscript => 4,
        InlineFormatKind::Superscript => 5,
        InlineFormatKind::Monospace => 6,
    }
}

fn walk_inline_children<'a>(
    element: &'a Element<'a>,
    visit: &mut impl FnMut(&'a Element<'a>),
) {
    visit(element);
    match element {
        Element::Container(container) => {
            for child in container.elements() {
                walk_inline_children(child, visit);
            }
        }
        Element::Anchor { elements, .. } => {
            for child in elements.iter() {
                walk_inline_children(child, visit);
            }
        }
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            for child in elements {
                walk_inline_children(child, visit);
            }
        }
        _ => {}
    }
}

fn segment_has_format_partial(elements: &[Element<'_>]) -> bool {
    let mut found = false;
    for element in elements {
        walk_inline_children(element, &mut |current| {
            if matches!(
                current,
                Element::Partial(
                    PartialElement::InlineFormatOpen(_)
                        | PartialElement::InlineFormatClose(_)
                        | PartialElement::InlineColorOpen(..)
                        | PartialElement::InlineColorClose
                )
            ) {
                found = true;
            }
        });
    }
    found
}

fn segment_has_literal_marker(elements: &[Element<'_>]) -> bool {
    let mut found = false;
    for element in elements {
        walk_inline_children(element, &mut |current| {
            if marker_text_of(current).is_some() {
                found = true;
            }
        });
    }
    found
}

pub(crate) fn segment_partials_balanced(elements: &[Element<'_>]) -> bool {
    let mut format_open = [0usize; 7];
    let mut format_close = [0usize; 7];
    let (mut color_open, mut color_close) = (0usize, 0usize);
    let (mut span_open, mut span_close) = (0usize, 0usize);
    let (mut size_open, mut size_close) = (0usize, 0usize);
    let (mut anchor_open, mut anchor_close) = (0usize, 0usize);
    let mut bail = false;
    for element in elements {
        walk_inline_children(element, &mut |current| match current {
            Element::Partial(PartialElement::InlineFormatOpen(kind)) => {
                format_open[format_kind_slot(*kind)] += 1;
            }
            Element::Partial(PartialElement::InlineFormatClose(kind)) => {
                format_close[format_kind_slot(*kind)] += 1;
            }
            Element::Partial(PartialElement::InlineColorOpen(..)) => color_open += 1,
            Element::Partial(PartialElement::InlineColorClose) => color_close += 1,
            Element::Partial(PartialElement::InlineSpanOpen(..)) => span_open += 1,
            Element::Partial(PartialElement::InlineSpanClose(_)) => span_close += 1,
            Element::Partial(PartialElement::InlineSizeOpen(..)) => size_open += 1,
            Element::Partial(PartialElement::InlineSizeClose(_)) => size_close += 1,
            Element::Partial(PartialElement::InlineAnchorOpen(..)) => anchor_open += 1,
            Element::Partial(PartialElement::InlineAnchorClose(_)) => anchor_close += 1,
            Element::Partial(
                PartialElement::WikidotEmptyInlineOwner
                | PartialElement::WikidotEmptyRawSpan,
            ) => {}
            Element::Partial(_) => bail = true,
            Element::List { .. } | Element::Table(_) | Element::DefinitionList(_) => {
                bail = true;
            }
            _ => {}
        });
        if bail {
            return false;
        }
    }
    !bail
        && format_open == format_close
        && color_open == color_close
        && span_open == span_close
        && size_open == size_close
        && anchor_open == anchor_close
}

fn is_lone_space(element: &Element<'_>) -> bool {
    matches!(element, Element::Text(text) if text.as_ref() == " ")
}

fn marker_text_of(element: &Element<'_>) -> Option<&'static str> {
    let Element::Text(text) = element else {
        return None;
    };
    RESUMED_MARKER_TEXTS
        .iter()
        .find(|marker| text.as_ref() == **marker)
        .copied()
}

fn deinject_resumed_segment_spaces(elements: &mut Vec<Element<'_>>) {
    let mut markers: Vec<(Vec<usize>, &'static str)> = Vec::new();
    let mut punct_paths: Vec<Vec<usize>> = Vec::new();
    collect_resumed_paths(elements, &[], &mut markers, &mut punct_paths);
    let mut remove_paths: Vec<Vec<usize>> = punct_paths;
    for marker in RESUMED_MARKER_TEXTS {
        let positions: Vec<&Vec<usize>> = markers
            .iter()
            .filter(|(_, text)| *text == marker)
            .map(|(path, _)| path)
            .collect();
        for pair in positions.chunks(2) {
            let opener: &Vec<usize> = pair[0];
            let Some(last) = opener.last() else { continue };
            let next = last + 1;
            let mut path = opener.clone();
            path.pop();
            path.push(next);
            if is_lone_space_at(elements, &path) {
                remove_paths.push(path);
            }
            if let Some(closer) = pair.get(1)
                && let Some(prev_index) =
                    closer.last().copied().and_then(|last| last.checked_sub(1))
            {
                let mut path = (*closer).clone();
                *path.last_mut().expect("marker path is non-empty") = prev_index;
                if is_lone_space_at(elements, &path) {
                    remove_paths.push(path);
                }
            }
        }
    }
    remove_paths.sort();
    remove_paths.dedup();
    for path in remove_paths.iter().rev() {
        remove_at_path(elements, path);
    }
}

fn collect_resumed_paths(
    children: &[Element<'_>],
    prefix: &[usize],
    markers: &mut Vec<(Vec<usize>, &'static str)>,
    punct_paths: &mut Vec<Vec<usize>>,
) {
    for (index, element) in children.iter().enumerate() {
        let mut path = prefix.to_vec();
        path.push(index);
        if let Some(marker) = marker_text_of(element) {
            markers.push((path.clone(), marker));
        }
        if is_lone_space(element)
            && matches!(children.get(index + 1), Some(next) if is_punct_only_text(next))
        {
            punct_paths.push(path.clone());
        }
        match element {
            Element::Container(container) => {
                collect_resumed_paths(container.elements(), &path, markers, punct_paths);
            }
            Element::Anchor { elements, .. } => {
                collect_resumed_paths(elements, &path, markers, punct_paths);
            }
            Element::Color(color) => {
                let ColorElement { elements, .. } = color.as_ref();
                collect_resumed_paths(elements, &path, markers, punct_paths);
            }
            _ => {}
        }
    }
}

fn is_punct_only_text(element: &Element<'_>) -> bool {
    matches!(element, Element::Text(text)
        if !text.is_empty()
            && text.chars().all(|character| character.is_ascii_punctuation()))
}

fn element_at_path<'a>(
    elements: &'a [Element<'a>],
    path: &[usize],
) -> Option<&'a Element<'a>> {
    let (head, rest) = path.split_first()?;
    let element = elements.get(*head)?;
    if rest.is_empty() {
        return Some(element);
    }
    match element {
        Element::Container(container) => element_at_path(container.elements(), rest),
        Element::Anchor { elements, .. } => element_at_path(elements, rest),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            element_at_path(elements, rest)
        }
        _ => None,
    }
}

fn is_lone_space_at(elements: &[Element<'_>], path: &[usize]) -> bool {
    element_at_path(elements, path).is_some_and(is_lone_space)
}

fn remove_at_path(elements: &mut Vec<Element<'_>>, path: &[usize]) {
    let Some((head, rest)) = path.split_first() else {
        return;
    };
    if rest.is_empty() {
        if *head < elements.len() {
            elements.remove(*head);
        }
        return;
    }
    if let Some(element) = elements.get_mut(*head) {
        match element {
            Element::Container(container) => {
                remove_at_path(container.elements_mut(), rest)
            }
            Element::Anchor { elements, .. } => {
                remove_at_path(elements, rest);
            }
            Element::Color(color) => {
                let ColorElement { elements, .. } = color.as_mut();
                remove_at_path(elements, rest);
            }
            _ => {}
        }
    }
}

fn repair_quote_span_boundary_spaces(elements: &mut Vec<Element<'_>>) {
    for element in elements.iter_mut() {
        if let Element::Container(container) = element {
            repair_quote_span_boundary_spaces(container.elements_mut());
        }
    }
    let mut index = 0usize;
    while index + 1 < elements.len() {
        let crosses_quote_line = match &elements[index] {
            Element::Container(container) => {
                container.ctype() == ContainerType::Strikethrough
                    && matches!(container.elements().last(), Some(Element::LineBreak))
            }
            _ => false,
        };
        if crosses_quote_line && let Element::Text(text) = &elements[index + 1] {
            let mut repaired = text.as_ref().to_string();
            let mut changed = false;
            if repaired.starts_with(' ') {
                repaired.remove(0);
                changed = true;
            }
            for marker in [
                "\u{2014}",
                "\u{2026}",
                "\u{00ab}",
                crate::preproc::typography::WIKIDOT_LEFT_GUILLEMET_SENTINEL_STR,
                "--",
                "...",
                "<<",
            ] {
                let spaced = format!(" {marker}");
                if repaired.ends_with(&spaced) {
                    let at = repaired.len() - spaced.len();
                    repaired.remove(at);
                    changed = true;
                    break;
                }
            }
            if changed {
                if repaired.is_empty() {
                    elements.remove(index + 1);
                } else {
                    elements[index + 1] = Element::Text(Cow::Owned(repaired));
                }
            }
            let mut cursor = index + 1;
            while cursor + 1 < elements.len() {
                let whitespace = matches!(&elements[cursor], Element::Text(text) if text.chars().all(|c| c == ' ' || c == '\t'));
                let typography = matches!(
                    &elements[cursor + 1],
                    Element::Text(text)
                        if matches!(
                            text.as_ref(),
                            "--" | "..." | "<<" | "\u{2014}" | "\u{2026}" | "\u{00ab}"
                        ) || text.as_ref()
                            == crate::preproc::typography::WIKIDOT_LEFT_GUILLEMET_SENTINEL_STR
                );
                if whitespace && typography {
                    elements.remove(cursor);
                } else {
                    cursor += 1;
                }
            }
        }
        index += 1;
    }
}

/// Marks a scored explicit list whose items contain no internal blank-line
/// paragraph break so inline formatting can cross from a preceding native
/// `* ` / `# ` list into it (REFCORR223 #565). Stripped by `inline_format`.
pub(crate) const WIKIDOT_LIST_SCORED_NO_BLANK_MARKER: &str =
    "data-ftml-list-scored-no-blank";

/// Marks bare elements emitted by an itemless uppercase scored explicit list
/// (`[[UL_]]...[[/ul]]`) or an empty scored explicit list bridge
/// (`[[ul_]][[/ul]]`) so inline formatting can cross from an adjacent native
/// list (REFCORR226 #571/#573). Unwrapped by `inline_format`.
pub(crate) const WIKIDOT_LIST_SCORED_BARE_BRIDGE_MARKER: &str =
    "data-ftml-list-scored-bare-bridge";

/// Marks a root explicit `[[ol]]` at EOF preceded mid-line (without whitespace)
/// by a `##color|` prefix so `inline_format` unwraps the lead paragraph after
/// pairing the color span into the list (REFCORR235 #616). Stripped by `inline_format`.
pub(crate) const WIKIDOT_LIST_BARE_COLOR_LEAD_EOF_MARKER: &str =
    "data-ftml-list-bare-color-lead-eof";

pub(crate) fn split_wikidot_inline_marker_text<'t>(text: &'t str) -> Vec<Element<'t>> {
    const TOKENS: [&str; 8] = ["**", "//", "__", "--", "^^", ",,", "{{", "}}"];
    let mut out = Vec::new();
    let mut pos = 0usize;
    let mut lit_start = 0usize;
    while pos + 2 <= text.len() {
        if let Some(slice) = text.get(pos..pos + 2)
            && TOKENS.contains(&slice)
        {
            if pos > lit_start {
                out.push(Element::Text(Cow::Borrowed(&text[lit_start..pos])));
            }
            out.push(Element::Text(Cow::Borrowed(slice)));
            pos += 2;
            lit_start = pos;
        } else {
            pos += text[pos..].chars().next().map_or(1, char::len_utf8);
        }
    }
    if lit_start < text.len() {
        out.push(Element::Text(Cow::Borrowed(&text[lit_start..])));
    }
    out
}

pub(crate) fn normalize_wikidot_cross_segments<'t>(
    segments: &mut [&mut Vec<Element<'t>>],
) {
    normalize_segments(segments, 0);
}

fn elements_start_with_pipe_row(elements: &[Element<'_>]) -> bool {
    let mut saw_pipe = false;
    let mut first = true;
    for element in elements {
        match element {
            Element::LineBreak | Element::LineBreaks(_) => return false,
            Element::Text(t) | Element::LiteralText(t) => {
                let trimmed = if first {
                    t.trim_start_matches([' ', '\t'])
                } else {
                    t.as_ref()
                };
                if trimmed.is_empty() {
                    continue;
                }
                if first {
                    first = false;
                    if trimmed.starts_with("||") {
                        saw_pipe = true;
                    } else {
                        return false;
                    }
                }
            }
            _ if first => return false,
            _ => {}
        }
    }
    saw_pipe
}

fn bare_run_before_starts_with_pipe_row(elements: &[Element<'_>], end: usize) -> bool {
    let mut start = end;
    while start > 0 {
        let candidate = &elements[start - 1];
        if matches!(candidate, Element::LineBreak | Element::LineBreaks(_))
            || !candidate.paragraph_safe()
        {
            break;
        }
        start -= 1;
    }
    start < end && elements_start_with_pipe_row(&elements[start..end])
}

fn is_scored_no_blank_explicit_list(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::List {
            wikidot_explicit_block: true,
            attributes,
            ..
        } if attributes.get().contains_key(WIKIDOT_LIST_SCORED_NO_BLANK_MARKER)
    )
}

fn scored_bare_bridge<'a, 't>(element: &'a Element<'t>) -> Option<&'a Container<'t>> {
    match element {
        Element::Container(container)
            if container.ctype() == ContainerType::Span
                && container
                    .attributes()
                    .get()
                    .contains_key(WIKIDOT_LIST_SCORED_BARE_BRIDGE_MARKER) =>
        {
            Some(container)
        }
        _ => None,
    }
}

fn scored_bare_bridge_mut<'a, 't>(
    element: &'a mut Element<'t>,
) -> Option<&'a mut Container<'t>> {
    match element {
        Element::Container(container)
            if container.ctype() == ContainerType::Span
                && container
                    .attributes()
                    .get()
                    .contains_key(WIKIDOT_LIST_SCORED_BARE_BRIDGE_MARKER) =>
        {
            Some(container)
        }
        _ => None,
    }
}

fn is_scored_bare_bridge(element: &Element<'_>) -> bool {
    scored_bare_bridge(element).is_some()
}

fn join_native_list_with_next_scored_explicit_list<'t>(elements: &mut Vec<Element<'t>>) {
    for index in 0..elements.len() {
        let current_is_native = matches!(
            &elements[index],
            Element::List {
                wikidot_explicit_block: false,
                ..
            }
        );
        let current_is_scored = is_scored_no_blank_explicit_list(&elements[index]);
        let next_is_native = matches!(
            elements.get(index + 1),
            Some(Element::List {
                wikidot_explicit_block: false,
                ..
            })
        );
        if (current_is_native
            && elements
                .get(index + 1)
                .is_some_and(is_scored_no_blank_explicit_list))
            || (current_is_scored && next_is_native)
        {
            let (head, tail) = elements.split_at_mut(index + 1);
            let mut segments = segment_vecs_mut(&mut head[index]);
            segments.extend(segment_vecs_mut(&mut tail[0]));
            normalize_segments(&mut segments, 1);
        } else if current_is_native && index + 1 < elements.len() {
            let (head, tail) = elements.split_at_mut(index + 1);
            let (bridge_part, following) = tail.split_at_mut(1);
            let bridge_element = &mut bridge_part[0];
            if let Some(bridge) = scored_bare_bridge_mut(bridge_element) {
                if bridge.elements().is_empty() {
                    if matches!(
                        following.first(),
                        Some(Element::List {
                            wikidot_explicit_block: false,
                            ..
                        })
                    ) {
                        let mut segments = segment_vecs_mut(&mut head[index]);
                        segments.extend(segment_vecs_mut(&mut following[0]));
                        normalize_segments(&mut segments, 1);
                    }
                } else {
                    let mut segments = segment_vecs_mut(&mut head[index]);
                    segments.push(bridge.elements_mut());
                    normalize_segments(&mut segments, 1);
                }
            }
        } else if next_is_native {
            let (head, tail) = elements.split_at_mut(index + 1);
            if let Some(container) = scored_bare_bridge_mut(&mut head[index])
                && !container.elements().is_empty()
            {
                let mut segments = Vec::new();
                segments.push(container.elements_mut());
                segments.extend(segment_vecs_mut(&mut tail[0]));
                normalize_segments(&mut segments, 1);
            }
        }
    }
    // REFCORR229 #590: absorb separator LineBreak between a literal pipe row
    // (`|| ...`) and a following indented scored explicit list (` [[ul_]]`).
    let mut remove_breaks = Vec::new();
    for index in 0..elements.len() {
        if matches!(elements[index], Element::LineBreak)
            && elements
                .get(index + 1)
                .is_some_and(is_scored_no_blank_explicit_list)
            && bare_run_before_starts_with_pipe_row(elements, index)
        {
            remove_breaks.push(index);
        }
    }
    for index in remove_breaks.into_iter().rev() {
        elements.remove(index);
    }
    let has_bridge = elements.iter().any(is_scored_bare_bridge);
    if has_bridge {
        let mut unwrapped = Vec::with_capacity(elements.len());
        let mut iter = mem::take(elements).into_iter().peekable();
        while let Some(mut element) = iter.next() {
            if let Element::Container(ref container) = element
                && container.ctype() == ContainerType::Paragraph
                && elements_start_with_pipe_row(container.elements())
                && iter.peek().is_some_and(|next| {
                    is_scored_bare_bridge(next)
                        && matches!(
                            next,
                            Element::Container(c) if !c.elements().is_empty()
                        )
                })
            {
                let (Element::Container(mut para), Some(Element::Container(mut bridge))) =
                    (element, iter.next())
                else {
                    unreachable!();
                };
                let mut combined = Vec::new();
                combined.append(para.elements_mut());
                combined.append(bridge.elements_mut());
                normalize_sequence_passes(&mut combined, false);
                unwrapped.extend(combined);
            } else if let Element::Container(container) = &mut element
                && container.ctype() == ContainerType::Span
                && container
                    .attributes()
                    .get()
                    .contains_key(WIKIDOT_LIST_SCORED_BARE_BRIDGE_MARKER)
            {
                unwrapped.append(container.elements_mut());
            } else {
                unwrapped.push(element);
            }
        }
        *elements = unwrapped;
    }
}

fn normalize_sequence_children<'t>(elements: &mut Vec<Element<'t>>) {
    join_native_list_with_next_scored_explicit_list(elements);
    join_paragraph_tail_with_next_explicit_list(elements);
    join_explicit_list_with_following_run(elements);
    if !elements.iter().any(is_segment_container) {
        for element in elements.iter_mut() {
            if matches!(
                element,
                Element::Container(container)
                    if container.ctype() == ContainerType::Monospace
            ) {
                visit_children_mut(element, &mut normalize_sequence_inside_monospace);
            } else {
                visit_children_mut(element, &mut normalize_sequence);
            }
            if let Element::Container(container) = element
                && container.ctype() == ContainerType::Blockquote
            {
                repair_quote_span_boundary_spaces(container.elements_mut());
                split_blockquote_crossed_paragraphs(container.elements_mut());
            }
        }
        return;
    }
    let defer = foster_deferral_indices(elements);
    let mut normalized = Vec::with_capacity(elements.len());
    let mut index = 0;
    for mut element in mem::take(elements) {
        if defer[index] {
            normalized.push(element);
            index += 1;
            continue;
        }
        if is_segment_container(&element) {
            if !normalize_segment_container_with_foster(&mut normalized, &mut element)
                && !normalize_segment_container_with_run(&mut normalized, &mut element)
            {
                normalize_segment_container(&mut element);
            }
        } else if matches!(
            &element,
            Element::Container(container)
                if container.ctype() == ContainerType::Monospace
        ) {
            visit_children_mut(&mut element, &mut normalize_sequence_inside_monospace);
        } else {
            visit_children_mut(&mut element, &mut normalize_sequence);
        }
        if let Element::Container(container) = &mut element
            && container.ctype() == ContainerType::Blockquote
        {
            repair_quote_span_boundary_spaces(container.elements_mut());
            split_blockquote_crossed_paragraphs(container.elements_mut());
        }
        normalized.push(element);
        index += 1;
    }
    for element in normalized.iter_mut() {
        if let Element::List { attributes, .. } = element {
            attributes.remove(WIKIDOT_LIST_SCORED_NO_BLANK_MARKER);
        }
    }
    *elements = normalized;
}

fn foster_deferral_indices<'t>(elements: &[Element<'t>]) -> Vec<bool> {
    let mut defer = vec![false; elements.len()];
    for index in 0..elements.len() {
        let Element::Table(table) = &elements[index] else {
            continue;
        };
        if table.table_type != TableType::Advanced {
            continue;
        }
        let mut cursor = index;
        while cursor > 0 {
            cursor -= 1;
            match &elements[cursor] {
                Element::Partial(PartialElement::WikidotFoster(_)) => {
                    defer[cursor] = true;
                }
                Element::LineBreak => {}
                _ => break,
            }
        }
    }
    defer
}

fn normalize_segment_container_with_run<'t>(
    preceding: &mut Vec<Element<'t>>,
    container: &mut Element<'t>,
) -> bool {
    let joinable = match container {
        Element::Table(table) => table.table_type == TableType::Simple,
        Element::DefinitionList(_) => true,
        // Live pairs an own-line opener before an EXPLICIT list with a
        // marker inside the items: an explicit list is transparent to
        // marker pairing, so the preceding run joins the items' segment
        // group. A NATIVE list stays unjoinable — live bars an outside
        // opener from pairing into it (the #1219 chunk barrier).
        Element::List {
            wikidot_explicit_block,
            attributes,
            ..
        } if *wikidot_explicit_block
            || attributes
                .get()
                .contains_key(WIKIDOT_LIST_SCORED_NO_BLANK_MARKER) =>
        {
            true
        }
        _ => false,
    };
    if !joinable {
        return false;
    }

    let mut run_start = preceding.len();
    while run_start > 0 {
        let candidate = &preceding[run_start - 1];
        if matches!(candidate, Element::LineBreaks(_)) || !candidate.paragraph_safe() {
            break;
        }
        run_start -= 1;
    }
    if run_start == preceding.len() {
        return false;
    }

    let padded = take_table_cell_edge_pads(container, 1);
    let mut run = preceding.split_off(run_start);
    let mut segments: Vec<&mut Vec<Element<'t>>> = vec![&mut run];
    segments.extend(segment_vecs_mut(container));
    normalize_segments_padded(&mut segments, 0, &padded);
    preceding.append(&mut run);
    true
}

fn is_segment_container(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::List { .. } | Element::DefinitionList(_) | Element::Table(_)
    )
}

fn hoist_kept_leading_space_pass<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    let mut changed = false;
    let mut index = 0;
    while index < elements.len() {
        if hoist_kept_leading_space_at(elements, index) {
            changed = true;
            if kept_space_separator_before(elements, index) {
                elements.insert(index, Element::Text(Cow::Borrowed(" ")));
                index += 1;
            }
        }
        index += 1;
    }
    changed
}

fn hoist_kept_leading_space_at<'t>(
    elements: &mut Vec<Element<'t>>,
    index: usize,
) -> bool {
    if matches!(
        &elements[index],
        Element::Partial(PartialElement::InlineFormatOpen(
            InlineFormatKind::Monospace
        )) | Element::Partial(PartialElement::InlineColorOpen(..))
    ) {
        return strip_partial_leading_run(elements, index);
    }
    match &mut elements[index] {
        Element::Container(container)
            if container.ctype() == ContainerType::Monospace =>
        {
            strip_kept_leading_run(container.elements_mut())
        }
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_mut();
            strip_kept_leading_run(elements)
        }
        _ => false,
    }
}

fn strip_kept_leading_run(children: &mut Vec<Element<'_>>) -> bool {
    let Some(Element::Text(first)) = children.first() else {
        return false;
    };
    let run = leading_pad_run_len(first);
    if run == 0 {
        return false;
    }
    if run < first.len() {
        if !first[run..].starts_with("--") {
            return false;
        }
        let rest = first[run..].to_owned();
        children[0] = Element::Text(Cow::Owned(rest));
        return true;
    }
    if !children.get(1).is_some_and(kept_space_dash_follows) {
        return false;
    }
    children.remove(0);
    true
}

fn strip_partial_leading_run<'t>(elements: &mut Vec<Element<'t>>, index: usize) -> bool {
    let Some(Element::Text(next)) = elements.get(index + 1) else {
        return false;
    };
    let run = leading_pad_run_len(next);
    if run == 0 {
        return false;
    }
    if run < next.len() {
        let rest = next[run..].to_owned();
        elements[index + 1] = Element::Text(Cow::Owned(rest));
    } else {
        elements.remove(index + 1);
    }
    true
}

fn leading_pad_run_len(text: &str) -> usize {
    text.bytes()
        .take_while(|byte| matches!(byte, b' ' | b'\t'))
        .count()
}

fn kept_space_dash_follows(element: &Element<'_>) -> bool {
    if is_plain_strike(element) {
        return true;
    }
    matches!(element, Element::Text(text) if text.starts_with("--"))
}

fn kept_space_separator_before(elements: &[Element<'_>], index: usize) -> bool {
    let Some(previous) = index.checked_sub(1).and_then(|prev| elements.get(prev)) else {
        return false;
    };
    match previous {
        Element::Text(text) => text
            .chars()
            .last()
            .is_some_and(|ch| !ch.is_ascii_whitespace()),
        Element::LineBreak | Element::LineBreaks(_) => false,
        _ => true,
    }
}

fn normalize_sequence_passes<'t>(
    elements: &mut Vec<Element<'t>>,
    inside_monospace: bool,
) -> bool {
    if !sequence_has_inline_repair_material(elements) {
        return false;
    }
    let mut any_changed = false;
    for _ in 0..MAX_NORMALIZATION_PASSES {
        let mut changed = repair_strike_span_close_steal_pass(elements)
            | repair_crossed_dash_shell_boundary_pass(elements)
            | repair_literal_marker_pairs_pass(elements, inside_monospace)
            | repair_fifo_triples_pass(elements)
            | repair_same_family_pass(elements)
            | repair_crossed_pass(elements)
            | repair_strike_split_close_pass(elements)
            | repair_raw_strike_pairs_pass(elements)
            | repair_strike_shed_pairs_pass(elements)
            | repair_strike_empty_raw_at_residue_pass(elements)
            | repair_script_split_close_pass(elements)
            | repair_script_pairs_pass(elements);
        if !inside_monospace {
            changed |= repair_trapped_opener_pass(elements);
            changed |= repair_monospace_split_close_pass(elements);
            changed |= repair_monospace_link_close_pass(elements);
        }
        changed |=
            repair_wikidot_scheme_star_pass(elements) | repair_dash_runs_pass(elements);
        any_changed |= changed;
        if !changed {
            break;
        }
    }
    any_changed
}

struct TextRun<'t> {
    parts: Vec<Cow<'t, str>>,
}

struct TextRunRef<'a> {
    parts: Vec<&'a str>,
}

impl<'a> TextRunRef<'a> {
    fn from_elements(elements: &'a [Element<'_>]) -> Option<Self> {
        let parts = elements
            .iter()
            .map(|element| match element {
                Element::Text(text) => Some(text.as_ref()),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self { parts })
    }

    fn at(elements: &'a [Element<'_>], start: usize) -> Option<(usize, Self)> {
        if !matches!(elements.get(start), Some(Element::Text(_))) {
            return None;
        }
        let mut end = start + 1;
        while matches!(elements.get(end), Some(Element::Text(_))) {
            end += 1;
        }
        Some((end, Self::from_elements(&elements[start..end])?))
    }

    fn joined(&self) -> Cow<'_, str> {
        if let [text] = self.parts.as_slice() {
            Cow::Borrowed(text)
        } else {
            Cow::Owned(self.parts.concat())
        }
    }

    fn without_ascii_prefix<'t>(&self, prefix_len: usize) -> Vec<Element<'t>> {
        let mut remaining = prefix_len;
        let mut replacement = Vec::new();
        for value in &self.parts {
            if remaining == 0 {
                replacement.push(Element::Text(Cow::Owned((*value).to_owned())));
            } else if value.len() <= remaining {
                remaining -= value.len();
            } else if let Some(tail) = value.get(remaining..) {
                replacement.push(Element::Text(Cow::Owned(tail.to_owned())));
                remaining = 0;
            } else {
                return self
                    .parts
                    .iter()
                    .map(|value| Element::Text(Cow::Owned((*value).to_owned())))
                    .collect();
            }
        }
        if remaining != 0 {
            return self
                .parts
                .iter()
                .map(|value| Element::Text(Cow::Owned((*value).to_owned())))
                .collect();
        }
        replacement
    }
}

impl<'t> TextRun<'t> {
    fn from_run(run: &TextRunRef<'_>) -> Self {
        Self {
            parts: run
                .parts
                .iter()
                .map(|text| Cow::Owned((*text).to_owned()))
                .collect(),
        }
    }
}

struct TextRunMut<'a, 't> {
    parts: Vec<&'a mut Cow<'t, str>>,
}

impl<'a, 't> TextRunMut<'a, 't> {
    fn at(elements: &'a mut [Element<'t>], start: usize) -> Option<(usize, Self)> {
        if !matches!(elements.get(start), Some(Element::Text(_))) {
            return None;
        }
        let mut end = start + 1;
        while matches!(elements.get(end), Some(Element::Text(_))) {
            end += 1;
        }
        let parts = elements[start..end]
            .iter_mut()
            .filter_map(text_cow_mut)
            .collect();
        Some((end, Self { parts }))
    }

    fn joined(&self) -> String {
        self.parts.iter().map(|text| &***text).collect()
    }
}

fn sequence_has_inline_repair_material(elements: &[Element<'_>]) -> bool {
    let Some(run) = TextRunRef::from_elements(elements) else {
        return true;
    };
    let mut previous = None::<char>;
    let mut before_previous = None::<char>;
    for (index, value) in run.parts.iter().enumerate() {
        let value = *value;
        if matches!(value, "**" | "//" | "__" | "{{" | "}}" | "##") {
            return true;
        }
        if matches!(value, "--" | ",," | "^^") {
            let next_starts_with_space = run
                .parts
                .get(index + 1)
                .is_some_and(|text| text.starts_with(' '));
            if !next_starts_with_space {
                return true;
            }
        }
        if value.contains('}') {
            return true;
        }
        for character in value.chars() {
            if before_previous == Some('-')
                && previous == Some('-')
                && !character.is_whitespace()
            {
                return true;
            }
            before_previous = previous;
            previous = Some(character);
        }
    }
    false
}

fn substitute_number_unit_spaces<'t>(elements: &mut [Element<'t>]) {
    let mut start = 0;
    while start < elements.len() {
        let Some((end, mut run)) = TextRunMut::at(elements, start) else {
            start += 1;
            continue;
        };
        if !run.parts.iter().any(|text| text.as_bytes().contains(&b' ')) {
            start = end;
            continue;
        }
        let joined = run.joined();
        let positions = crate::preproc::typography::wikidot_nbsp_space_positions(&joined);
        if !positions.is_empty() {
            let mut position_iter = positions.into_iter().peekable();
            let mut base = 0usize;
            for text in &mut run.parts {
                let span_end = base + text.len();
                let mut local = Vec::new();
                while let Some(&position) = position_iter.peek() {
                    if position >= span_end {
                        break;
                    }
                    position_iter.next();
                    local.extend(position.checked_sub(base));
                }
                if !local.is_empty() {
                    if let Some(substituted) =
                        substitute_text_space_positions(text, &local)
                    {
                        **text = Cow::Owned(substituted);
                    }
                }
                base = span_end;
            }
        }
        start = end;
    }
}

fn substitute_text_space_positions(text: &str, positions: &[usize]) -> Option<String> {
    let mut substituted = String::with_capacity(text.len() + positions.len());
    let mut last = 0usize;
    for &position in positions {
        if text.as_bytes().get(position) != Some(&b' ') {
            return None;
        }
        substituted.push_str(text.get(last..position)?);
        substituted.push(crate::preproc::typography::WIKIDOT_TYPOGRAPHY_NBSP_SENTINEL);
        last = position + 1;
    }
    substituted.push_str(text.get(last..)?);
    Some(substituted)
}

fn is_suppression_seam(element: &Element<'_>) -> bool {
    matches!(element, Element::Delayed(delayed) if delayed.is_suppression_seam())
}

fn substitute_ellipses(elements: &mut Vec<Element<'_>>) {
    let mut start = 0;
    while start < elements.len() {
        let Some((end, run_ref)) = TextRunRef::at(elements, start) else {
            start += 1;
            continue;
        };
        let touches_seam = elements[..start].last().is_some_and(is_suppression_seam)
            || elements[end..].first().is_some_and(is_suppression_seam);
        if touches_seam
            || !elements[start..end].iter().any(|element| {
                matches!(element, Element::Text(text) if text.as_bytes().contains(&b'.'))
            })
        {
            start = end;
            continue;
        }
        let joined = run_ref.joined();
        let matches = ellipsis_match_ranges(&joined);
        if matches.is_empty() {
            start = end;
            continue;
        }
        let run = TextRun::from_run(&run_ref);
        elements.drain(start..end);
        let rebuilt = ellipsis_rebuilt_run(run, &matches);
        let rebuilt_len = rebuilt.len();
        elements.splice(start..start, rebuilt).for_each(drop);
        start += rebuilt_len;
    }
}

fn ellipsis_match_ranges(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let mut ranges = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'.' {
            if text[index..].starts_with("...") {
                ranges.push(index..index + 3);
                index += 3;
                continue;
            }
            if text[index..].starts_with(". . .") {
                ranges.push(index..index + 5);
                index += 5;
                continue;
            }
        }
        index += 1;
    }
    ranges
}

fn ellipsis_rebuilt_run<'t>(
    run: TextRun<'t>,
    matches: &[Range<usize>],
) -> Vec<Element<'t>> {
    let mut spans = Vec::with_capacity(run.parts.len());
    let mut base = 0usize;
    for text in &run.parts {
        spans.push(base..base + text.len());
        base += text.len();
    }

    let mut output = Vec::with_capacity(run.parts.len());
    let mut cursor = 0usize;
    for range in matches {
        if !push_ellipsis_gap(&mut output, &run.parts, &spans, cursor..range.start) {
            return run.parts.into_iter().map(Element::Text).collect();
        }
        output.push(Element::Text(Cow::Borrowed("\u{2026}")));
        cursor = range.end;
    }
    if !push_ellipsis_gap(&mut output, &run.parts, &spans, cursor..base) {
        return run.parts.into_iter().map(Element::Text).collect();
    }
    output
}

fn push_ellipsis_gap<'t>(
    output: &mut Vec<Element<'t>>,
    run: &[Cow<'t, str>],
    spans: &[Range<usize>],
    gap: Range<usize>,
) -> bool {
    if gap.is_empty() {
        return true;
    }
    for (text, span) in run.iter().zip(spans.iter()) {
        let overlap_start = gap.start.max(span.start);
        let overlap_end = gap.end.min(span.end);
        if overlap_start >= overlap_end {
            continue;
        }
        if overlap_start == span.start && overlap_end == span.end {
            output.push(Element::Text(text.clone()));
        } else if let Some(piece) =
            text.get(overlap_start - span.start..overlap_end - span.start)
        {
            output.push(Element::Text(Cow::Owned(piece.to_owned())));
        } else {
            return false;
        }
    }
    true
}

#[inline]
fn is_outer_candidate_marker(element: &Element<'_>) -> bool {
    matches!(
        text(element),
        Some("**" | "//" | "__" | "--" | ",," | "^^" | "{{" | "##")
    )
}

fn repair_fifo_triples_pass<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    if elements
        .iter()
        .filter(|element| is_outer_candidate_marker(element))
        .take(2)
        .count()
        < 2
    {
        return false;
    }
    let candidates = outer_candidates(elements);
    if candidates.iter().filter(|c| c.is_some()).count() < 2 {
        return false;
    }
    let next_candidates = next_candidate_indices(&candidates);
    let next_formatters = next_any_formatter_indices(elements);
    let mut input = take_elements(elements);
    let mut output = Vec::with_capacity(input.len());
    let mut changed = false;
    let mut index = 0;

    while index < input.len() {
        let Some(outer) = candidates[index].as_ref() else {
            output.push(take_element(&mut input, index));
            index += 1;
            continue;
        };
        let outer_end = index + outer.opener_len - 1;
        let Some(middle_index) = next_candidates[outer_end] else {
            output.push(take_element(&mut input, index));
            index += 1;
            continue;
        };
        let middle = candidates[middle_index]
            .as_ref()
            .expect("candidate index points to a candidate");
        let middle_end = middle_index + middle.opener_len - 1;
        let Some(inner_index) = next_formatters[middle_end] else {
            output.push(take_element(&mut input, index));
            index += 1;
            continue;
        };
        let Some((inner_shell, children)) = input[inner_index]
            .as_ref()
            .and_then(FormatShell::from_element_parts)
        else {
            unreachable!();
        };
        let outer_kind = outer.shell.kind();
        let middle_kind = middle.shell.kind();
        let inner_kind = inner_shell.kind();
        if outer_kind == middle_kind
            || outer_kind == inner_kind
            || middle_kind == inner_kind
        {
            output.push(take_element(&mut input, index));
            index += 1;
            continue;
        }
        let Some(outer_close) = find_text_marker(children, outer_kind.close_marker())
        else {
            output.push(take_element(&mut input, index));
            index += 1;
            continue;
        };
        let Some(middle_close) = children[outer_close + 1..]
            .iter()
            .position(|element| is_exact_text(element, middle_kind.close_marker()))
            .map(|relative| outer_close + 1 + relative)
        else {
            output.push(take_element(&mut input, index));
            index += 1;
            continue;
        };

        discard_range(&mut input, index..index + outer.opener_len);
        let outer_prefix = take_range(&mut input, index + outer.opener_len..middle_index);
        discard_range(&mut input, middle_index..middle_index + middle.opener_len);
        let middle_prefix =
            take_range(&mut input, middle_index + middle.opener_len..inner_index);
        let inner = take_element(&mut input, inner_index);
        let (inner_shell, mut inner_children) =
            FormatShell::into_parts(inner).expect("formatter index has a shell");
        let after_middle = inner_children.split_off(middle_close + 1);
        inner_children.pop();
        let mut between_closes = inner_children.split_off(outer_close + 1);
        inner_children.pop();

        let initial_inner = inner_shell.build(inner_children);
        let mut initial_middle_children = middle_prefix;
        initial_middle_children.push(initial_inner);
        let outer_matches_inner = outer.shell.wikidot_tag() == inner_shell.wikidot_tag();
        let outer_matches_middle =
            outer.shell.wikidot_tag() == middle.shell.wikidot_tag();
        let middle_matches_inner =
            middle.shell.wikidot_tag() == inner_shell.wikidot_tag();
        let mut outer_children = outer_prefix;

        if outer_matches_inner {
            initial_middle_children.append(&mut between_closes);
            outer_children.push(middle.shell.build(initial_middle_children));
            outer_children.extend(after_middle);
        } else {
            outer_children.push(middle.shell.build(initial_middle_children));
            let separator = take_leading_ascii_space(&mut between_closes);
            if separator {
                outer_children.push(Element::Text(Cow::Borrowed(" ")));
            }
            if middle_matches_inner {
                if !between_closes.is_empty() {
                    outer_children.push(middle.shell.build(between_closes));
                }
                outer_children.extend(after_middle);
            } else if outer_matches_middle {
                if !between_closes.is_empty() {
                    outer_children.push(inner_shell.build(between_closes));
                }
                outer_children.extend(after_middle);
            } else {
                let mut continued_inner_children = Vec::new();
                if !between_closes.is_empty() {
                    continued_inner_children.push(middle.shell.build(between_closes));
                }
                continued_inner_children.extend(after_middle);
                if !continued_inner_children.is_empty() {
                    outer_children.push(inner_shell.build(continued_inner_children));
                }
            }
        }

        output.push(outer.shell.build(outer_children));
        index = inner_index + 1;
        changed = true;
    }

    *elements = output;
    changed
}

fn repair_same_family_pass<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    if !elements.iter().any(is_outer_candidate_marker) {
        return false;
    }
    let candidates = outer_candidates(elements);
    if !candidates.iter().any(|c| {
        c.as_ref()
            .is_some_and(|o| o.shell.kind().same_family_recovery())
    }) {
        return false;
    }
    let next_formatters = next_formatter_indices(elements);
    let mut input = take_elements(elements);
    let mut output = Vec::with_capacity(input.len());
    let mut changed = false;
    let mut index = 0;

    while index < input.len() {
        let Some(outer) = candidates[index].as_ref() else {
            output.push(take_element(&mut input, index));
            index += 1;
            continue;
        };
        let kind = outer.shell.kind();
        if !kind.same_family_recovery() {
            output.push(take_element(&mut input, index));
            index += 1;
            continue;
        }
        let opener_end = index + outer.opener_len - 1;
        let Some(inner_index) = next_formatters[opener_end][kind.index()] else {
            output.push(take_element(&mut input, index));
            index += 1;
            continue;
        };

        discard_range(&mut input, index..index + outer.opener_len);
        let mut outer_elements =
            take_range(&mut input, index + outer.opener_len..inner_index);
        let inner = take_element(&mut input, inner_index);
        let (_, inner_elements) =
            FormatShell::into_parts(inner).expect("formatter index has a shell");
        outer_elements.push(Element::Text(Cow::Borrowed(outer.literal_marker)));
        outer_elements.extend(inner_elements);
        output.push(outer.shell.build(outer_elements));
        index = inner_index + 1;
        changed = true;
    }

    *elements = output;
    changed
}

#[derive(Clone, Copy)]
struct CrossTarget {
    inner_index: usize,
    marker_index: usize,
}

fn repair_trapped_opener_pass<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    let mut changed = false;
    let mut index = 0;
    while index < elements.len() {
        if !trapped_opener_at(elements, index) {
            index += 1;
            continue;
        }
        let element = elements.remove(index);
        let (_, children) =
            FormatShell::into_parts(element).expect("formatter index has a shell");
        let mut replacement = Vec::with_capacity(children.len() + 2);
        replacement.push(Element::Partial(PartialElement::InlineFormatOpen(
            InlineFormatKind::Strikethrough,
        )));
        replacement.extend(children);
        replacement.push(Element::Partial(PartialElement::InlineFormatClose(
            InlineFormatKind::Strikethrough,
        )));
        elements.splice(index..index, replacement);
        changed = true;
        index += 1;
    }
    changed
}

fn trapped_opener_at(elements: &[Element<'_>], index: usize) -> bool {
    let Some(FormatShell::Container {
        kind: InlineFormatKind::Strikethrough,
        attributes,
        ..
    }) = FormatShell::from_element(&elements[index])
    else {
        return false;
    };
    if !attributes.get().is_empty() {
        return false;
    }
    let children = formatter_children(&elements[index])
        .expect("FormatShell::Container always has formatter children");
    if children
        .iter()
        .any(|child| pairing_barrier(child) || element_contains_link(child))
    {
        return false;
    }
    let candidates = outer_candidates(children);
    let Some(kind) =
        candidates
            .iter()
            .enumerate()
            .find_map(|(child_index, candidate)| {
                let candidate = candidate.as_ref()?;
                let kind = candidate.shell.kind();
                (kind != FormatKind::Strike
                    && trapped_candidate_orphaned(children, child_index, candidate))
                .then_some(kind)
            })
    else {
        return false;
    };
    let close_marker = kind.close_marker();
    for element in &elements[index + 1..] {
        if is_exact_text(element, close_marker) {
            return true;
        }
        if pairing_barrier(element) {
            return false;
        }
    }
    false
}

fn trapped_candidate_orphaned(
    children: &[Element<'_>],
    index: usize,
    candidate: &OuterCandidate<'_>,
) -> bool {
    let kind = candidate.shell.kind();
    let rest = &children[index + candidate.opener_len..];
    match kind {
        FormatKind::Color => !rest.iter().any(|element| is_exact_text(element, "##")),
        FormatKind::Subscript | FormatKind::Superscript => {
            let marker = kind.close_marker();
            !rest.iter().enumerate().any(|(offset, element)| {
                is_exact_text(element, marker)
                    && !element_ends_with_ascii_space(
                        &children[index + candidate.opener_len + offset - 1],
                    )
            })
        }
        _ => {
            let marker = kind.close_marker();
            !rest.iter().any(|element| is_exact_text(element, marker))
        }
    }
}

fn repair_crossed_pass<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    if !elements.iter().any(is_outer_candidate_marker) {
        return false;
    }
    let candidates = outer_candidates(elements);
    if !candidates.iter().any(Option::is_some) {
        return false;
    }
    let next_crossed = next_crossed_indices(elements);
    let mut input = take_elements(elements);
    let mut output = Vec::with_capacity(input.len());
    let mut changed = false;
    let mut index = 0;

    while index < input.len() {
        let Some(outer) = candidates[index].as_ref() else {
            output.push(take_element(&mut input, index));
            index += 1;
            continue;
        };
        let opener_end = index + outer.opener_len - 1;
        let Some(target) = next_crossed[opener_end][outer.shell.kind().index()] else {
            output.push(take_element(&mut input, index));
            index += 1;
            continue;
        };

        discard_range(&mut input, index..index + outer.opener_len);
        let mut outer_elements =
            take_range(&mut input, index + outer.opener_len..target.inner_index);
        let inner = take_element(&mut input, target.inner_index);
        let (inner_shell, mut inner_elements) =
            FormatShell::into_parts(inner).expect("formatter index has a shell");
        let mut continuation = inner_elements.split_off(target.marker_index + 1);
        inner_elements.pop();
        outer_elements.push(inner_shell.build(inner_elements));

        if outer.shell.wikidot_tag() == inner_shell.wikidot_tag() {
            outer_elements.append(&mut continuation);
            output.push(outer.shell.build(outer_elements));
        } else {
            let separator = take_leading_ascii_space(&mut continuation);
            output.push(outer.shell.build(outer_elements));
            if separator {
                output.push(Element::Text(Cow::Borrowed(" ")));
            }
            if !continuation.is_empty() {
                output.push(inner_shell.build(continuation));
            }
        }
        index = target.inner_index + 1;
        changed = true;
    }

    *elements = output;
    changed
}

fn repair_strike_span_close_steal_pass<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    if !elements.iter().any(|element| is_exact_text(element, "--")) {
        return false;
    }
    let next_closes = next_valid_dash_closes(elements);
    let mut input = take_elements(elements);
    let mut output = Vec::with_capacity(input.len());
    let mut open_span = false;
    let mut changed = false;
    let mut index = 0;

    while index < input.len() {
        let opener = input[index].as_ref().is_some_and(|element| {
            is_exact_text(element, "--")
                && !dash_marker_occupies_its_line_at(&input, index)
        });
        let next_is_span_close = input
            .get(index + 1)
            .and_then(Option::as_ref)
            .is_some_and(|element| {
                matches!(
                    element,
                    Element::Partial(PartialElement::InlineSpanClose(_))
                )
            });
        if !(opener && next_is_span_close && open_span) || next_closes[index].is_none() {
            let element = take_element(&mut input, index);
            note_open_span(&element, &mut open_span);
            output.push(element);
            index += 1;
            continue;
        }
        let close = next_closes[index].expect("guarded dash close");
        let span_close = take_element(&mut input, index + 1);
        discard_range(&mut input, index..index + 1);
        let contents = take_range(&mut input, index + 1..close);
        discard_range(&mut input, close..close + 1);
        for element in &contents {
            note_open_span(element, &mut open_span);
        }
        output.extend(contents);
        output.push(span_close);
        open_span = false;
        index = close + 1;
        changed = true;
    }

    *elements = output;
    changed
}

fn note_open_span(element: &Element<'_>, open_span: &mut bool) {
    match element {
        Element::Partial(PartialElement::InlineSpanOpen(..)) => *open_span = true,
        Element::Partial(PartialElement::InlineSpanClose(_)) => *open_span = false,
        _ => {}
    }
}

fn repair_raw_strike_pairs_pass<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    if !elements.iter().any(|element| is_exact_text(element, "--")) {
        return false;
    }
    let next_closes = next_valid_dash_closes(elements);
    let mut input = take_elements(elements);
    let mut output = Vec::with_capacity(input.len());
    let mut changed = false;
    let mut index = 0;

    while index < input.len() {
        let valid_open = input[index].as_ref().is_some_and(|element| {
            is_exact_text(element, "--")
                && !dash_marker_occupies_its_line_at(&input, index)
        }) && input.get(index + 1).and_then(Option::as_ref).is_none_or(
            |element| {
                !element_starts_with_ascii_space(element)
                    && !matches!(
                        element,
                        Element::Partial(PartialElement::InlineSpanClose(_))
                    )
            },
        );
        let Some(close) = valid_open.then(|| next_closes[index]).flatten() else {
            output.push(take_element(&mut input, index));
            index += 1;
            continue;
        };
        let run_len = input[close]
            .as_ref()
            .and_then(dash_run_len)
            .expect("dash close index points to a dash run");
        discard_range(&mut input, index..index + 1);
        let contents = take_range(&mut input, index + 1..close);
        discard_range(&mut input, close..close + 1);
        output.push(strike_shell().build(contents));
        if run_len > 2 {
            output.push(Element::Text(Cow::Owned("-".repeat(run_len - 2))));
        }
        index = close + 1;
        changed = true;
    }

    *elements = output;
    changed
}

fn strike_close_split(value: &str) -> Option<(&str, &str)> {
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'-' {
            index += 1;
            continue;
        }
        let run_end = index
            + bytes[index..]
                .iter()
                .take_while(|byte| **byte == b'-')
                .count();
        if run_end - index >= 2 {
            let before = &value[..index];
            if before.is_empty() || is_shed_text(before) {
                return Some((before, &value[index + 2..]));
            }
            return None;
        }
        index = run_end;
    }
    None
}

fn dash_split_pieces(value: &str) -> Vec<String> {
    let bytes = value.as_bytes();
    let mut pieces = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'-' {
            let run_end = index
                + bytes[index..]
                    .iter()
                    .take_while(|byte| **byte == b'-')
                    .count();
            if run_end - index >= 2 {
                if start < index {
                    pieces.push(value[start..index].to_string());
                }
                pieces.push(value[index..run_end].to_string());
                start = run_end;
            }
            index = run_end;
        } else {
            index += 1;
        }
    }
    if start < value.len() {
        pieces.push(value[start..].to_string());
    }
    pieces
}

fn push_dash_split_text<'t>(output: &mut Vec<Element<'t>>, value: &str) {
    for piece in dash_split_pieces(value) {
        output.push(Element::Text(Cow::Owned(piece)));
    }
}

fn repair_strike_split_close_pass<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    if !elements.iter().any(|element| {
        matches!(
            element,
            Element::Container(container)
                if container.ctype() == ContainerType::Strikethrough
        )
    }) {
        return false;
    }
    let mut output = Vec::with_capacity(elements.len());
    let mut changed = false;

    for element in mem::take(elements) {
        let preceded_by_link = matches!(output.last(), Some(Element::Link { .. }));
        let is_strike = matches!(
            &element,
            Element::Container(container) if container.ctype() == ContainerType::Strikethrough
        );
        if !is_strike {
            output.push(element);
            continue;
        }
        let (shell, mut children) =
            FormatShell::into_parts(element).expect("formatter index has a shell");
        match strike_split_close(&children, preceded_by_link) {
            Some(StrikeSplitClose {
                child_index,
                prefix,
                suffix,
                emit_close_marker,
            }) => {
                let mut tail: Vec<Element<'t>> =
                    children.drain(child_index + 1..).collect();
                children.truncate(child_index);
                if !prefix.is_empty() {
                    children.push(Element::Text(Cow::Owned(prefix)));
                }
                if matches!(children.last(), Some(Element::Text(text)) if text.ends_with('\n'))
                {
                    children
                        .push(Element::Partial(PartialElement::WikidotEmptyInlineOwner));
                }
                output.push(shell.build(children));
                push_dash_split_text(&mut output, &suffix);
                output.append(&mut tail);
                if emit_close_marker {
                    output.push(Element::Text(FormatKind::Strike.close_marker().into()));
                }
                changed = true;
            }
            None => output.push(shell.build(children)),
        }
    }

    *elements = output;
    changed
}

fn unicode_whitespace_opener_tail(children: &[Element<'_>]) -> bool {
    matches!(
        children.first(),
        Some(Element::Text(value))
            if value.chars().next_back().is_some_and(|ch| {
                ch.is_whitespace() && !ch.is_ascii_whitespace()
            })
    )
}

fn trailing_dash_residual_start<'a>(
    children: &'a [Element<'_>],
) -> Option<(usize, &'a str)> {
    let mut index = children.len();
    let mut total = 0;
    let mut first = None;
    while let Some((next_index, Element::Text(value))) = index
        .checked_sub(1)
        .and_then(|previous| children.get(previous).map(|element| (previous, element)))
    {
        if value.is_empty() || !value.bytes().all(|byte| byte == b'-') {
            break;
        }
        index = next_index;
        total += value.len();
        first = Some((index, value.as_ref()));
    }
    (index > 0 && total >= 2).then_some(first).flatten()
}

struct StrikeSplitClose {
    child_index: usize,
    prefix: String,
    suffix: String,
    emit_close_marker: bool,
}

struct InlineSplitClose {
    index: usize,
    prefix: String,
    suffix: String,
}

fn strike_split_close(
    children: &[Element<'_>],
    preceded_by_link: bool,
) -> Option<StrikeSplitClose> {
    if unicode_whitespace_opener_tail(children)
        && let Some((child_index, value)) = trailing_dash_residual_start(children)
    {
        return Some(StrikeSplitClose {
            child_index,
            prefix: String::new(),
            suffix: value.to_owned(),
            emit_close_marker: false,
        });
    }
    if children.len() == 2
        && matches!(&children[0], Element::LineBreak)
        && let Element::Text(value) = &children[1]
        && let Some(rest) = value.strip_prefix('\n')
    {
        let run_len = rest.bytes().take_while(|byte| *byte == b'-').count();
        if run_len >= 4 || (preceded_by_link && run_len >= 2) {
            return Some(StrikeSplitClose {
                child_index: 1,
                prefix: "\n".to_string(),
                suffix: rest[2..].to_string(),
                emit_close_marker: true,
            });
        }
    }
    if children.len() >= 2 {
        let last = children.len() - 1;
        if let Element::Text(value) = &children[last] {
            let run_len = value.bytes().take_while(|byte| *byte == b'-').count();
            let newline_before = matches!(&children[last - 1], Element::LineBreak)
                || matches!(&children[last - 1], Element::Text(text) if text.ends_with('\n'));
            if newline_before && (run_len >= 4 || (preceded_by_link && run_len >= 2)) {
                return Some(StrikeSplitClose {
                    child_index: last,
                    prefix: String::new(),
                    suffix: value[2..].to_string(),
                    emit_close_marker: true,
                });
            }
        }
    }
    if children.len() < 3 {
        return None;
    }
    for child_index in 1..children.len() {
        let Element::Text(value) = &children[child_index] else {
            continue;
        };
        let run_len = value.bytes().take_while(|byte| *byte == b'-').count();
        if run_len == value.len()
            && matches!(&children[child_index - 1], Element::LineBreak)
            && (run_len >= 4 || (preceded_by_link && run_len >= 2))
        {
            return Some(StrikeSplitClose {
                child_index,
                prefix: String::new(),
                suffix: value[2..].to_string(),
                emit_close_marker: true,
            });
        }
    }
    let links = link_prefix_counts(children);
    for child_index in 1..children.len() - 1 {
        let Element::Text(value) = &children[child_index] else {
            continue;
        };
        let Some((prefix, suffix)) = strike_close_split(value.as_ref()) else {
            continue;
        };
        if prefix.is_empty() && element_ends_with_ascii_space(&children[child_index - 1])
        {
            continue;
        }
        if links[child_index] == links[0] {
            continue;
        }
        return Some(StrikeSplitClose {
            child_index,
            prefix: prefix.to_string(),
            suffix: suffix.to_string(),
            emit_close_marker: true,
        });
    }
    None
}

fn repair_strike_shed_pairs_pass<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    if !elements.iter().any(|element| {
        is_exact_text(element, "--")
            || dash_run_len(element).is_some_and(|len| (3..=4).contains(&len))
    }) {
        return false;
    }
    let mut input = take_elements(elements);
    let next_close = strike_shed_close_candidates(&input);
    let next_link =
        next_matching_indices(&input, |_, element| element_contains_link(element));
    let mut output = Vec::with_capacity(input.len());
    let mut changed = false;
    let mut index = 0;

    while index < input.len() {
        let Some((opener_len, excess)) = strike_shed_opener(&input, index) else {
            output.push(take_element(&mut input, index));
            index += 1;
            continue;
        };
        let Some(InlineSplitClose {
            index: close,
            prefix,
            suffix,
        }) = strike_shed_close(&input, index, opener_len, &next_close, &next_link)
        else {
            output.push(take_element(&mut input, index));
            index += 1;
            continue;
        };
        discard_range(&mut input, index..index + opener_len);
        let mut contents = Vec::new();
        if excess > 0 {
            contents.push(Element::Text(Cow::Owned("-".repeat(excess))));
        }
        contents.extend(take_range(&mut input, index + opener_len..close));
        if !prefix.is_empty() {
            contents.push(Element::Text(Cow::Owned(prefix)));
        }
        discard_range(&mut input, close..close + 1);
        output.push(strike_shell().build(contents));
        push_dash_split_text(&mut output, &suffix);
        index = close + 1;
        changed = true;
    }

    *elements = output;
    changed
}

fn strike_shed_opener(
    input: &[Option<Element<'_>>],
    index: usize,
) -> Option<(usize, usize)> {
    let element = input[index].as_ref()?;
    if is_exact_text(element, "--") {
        let next = input.get(index + 1).and_then(Option::as_ref);
        if next.is_some_and(element_starts_with_ascii_space)
            || dash_marker_occupies_its_line_at(input, index)
        {
            return None;
        }
        return Some((1, 0));
    }
    let run_len = dash_run_len(element)?;
    if !(3..=4).contains(&run_len) {
        return None;
    }
    Some((1, run_len - 2))
}

fn strike_shed_close_candidates(input: &[Option<Element<'_>>]) -> Vec<Option<usize>> {
    next_matching_indices(input, |index, element| {
        if index == 0 || dash_marker_occupies_its_line_at(input, index) {
            return false;
        }
        let Element::Text(value) = element else {
            return false;
        };
        let Some((prefix, _)) = strike_close_split(value.as_ref()) else {
            return false;
        };
        !prefix.is_empty()
            || !input[index - 1]
                .as_ref()
                .is_some_and(|previous| element_ends_with_ascii_space(previous))
    })
}

fn strike_shed_close(
    input: &[Option<Element<'_>>],
    opener: usize,
    opener_len: usize,
    next_close: &[Option<usize>],
    next_link: &[Option<usize>],
) -> Option<InlineSplitClose> {
    let first = opener + opener_len;
    let mut close = next_close.get(first).copied().flatten()?;
    let mut pieces = strike_shed_close_at(input, close)?;
    if close == first && pieces.0.is_empty() {
        close = next_close.get(close + 1).copied().flatten()?;
        pieces = strike_shed_close_at(input, close)?;
    }
    let link = next_link.get(first).copied().flatten()?;
    if link >= close {
        return None;
    }
    Some(InlineSplitClose {
        index: close,
        prefix: pieces.0.to_string(),
        suffix: pieces.1.to_string(),
    })
}

fn strike_shed_close_at<'a, 't>(
    input: &'a [Option<Element<'t>>],
    index: usize,
) -> Option<(&'a str, &'a str)> {
    let Element::Text(value) = input.get(index)?.as_ref()? else {
        return None;
    };
    strike_close_split(value.as_ref())
}

/// Live Wikidot (REFCORR75): when a strikethrough's closing `--` is
/// immediately preceded by a canceled empty `@@@@` raw owner, the 2 or 3
/// trailing literal `@` bytes owned by that construct stay inside the
/// strikethrough span rather than after `</span>`.
fn repair_strike_empty_raw_at_residue_pass<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    let mut changed = false;
    let mut index = 0;

    while index < elements.len() {
        let ends_with_empty_owner = matches!(
            &elements[index],
            Element::Container(container)
                if container.ctype() == ContainerType::Strikethrough
                    && matches!(
                        container.elements().last(),
                        Some(Element::Partial(
                            PartialElement::WikidotEmptyInlineOwner
                                | PartialElement::WikidotEmptyRawSpan
                        ))
                    )
        );
        if !ends_with_empty_owner {
            index += 1;
            continue;
        }

        let Some((run_end, run)) = TextRunRef::at(elements, index + 1) else {
            index += 1;
            continue;
        };
        let mut at_count = 0usize;
        for value in &run.parts {
            let leading = value.bytes().take_while(|byte| *byte == b'@').count();
            at_count += leading;
            if leading < value.len() {
                break;
            }
        }

        if at_count != 2 && at_count != 3 {
            index += 1;
            continue;
        }

        let replacement = run.without_ascii_prefix(at_count);
        elements.splice(index + 1..run_end, replacement);

        let (shell, mut children) = FormatShell::into_parts(elements[index].clone())
            .expect("strike container has a shell");
        children.pop();
        children.push(Element::Text(Cow::Borrowed(if at_count == 2 {
            "@@"
        } else {
            "@@@"
        })));
        elements[index] = shell.build(children);
        changed = true;
        index += 1;
    }

    changed
}

pub(crate) fn element_contains_link(element: &Element<'_>) -> bool {
    matches!(element, Element::Link { .. })
        || formatter_children(element)
            .is_some_and(|children| children.iter().any(element_contains_link))
}

fn link_prefix_counts(elements: &[Element<'_>]) -> Vec<usize> {
    let mut counts = Vec::with_capacity(elements.len() + 1);
    counts.push(0);
    let mut total = 0usize;
    for element in elements {
        total += usize::from(element_contains_link(element));
        counts.push(total);
    }
    counts
}

fn taken_link_prefix_counts(elements: &[Option<Element<'_>>]) -> Vec<usize> {
    let mut counts = Vec::with_capacity(elements.len() + 1);
    counts.push(0);
    let mut total = 0usize;
    for element in elements {
        if let Some(element) = element {
            total += usize::from(element_contains_link(element));
        }
        counts.push(total);
    }
    counts
}

fn next_matching_indices<'t>(
    elements: &[Option<Element<'t>>],
    matches: impl Fn(usize, &Element<'t>) -> bool,
) -> Vec<Option<usize>> {
    let mut result = vec![None; elements.len()];
    let mut next = None;
    for index in (0..elements.len()).rev() {
        if elements[index]
            .as_ref()
            .is_some_and(|element| matches(index, element))
        {
            next = Some(index);
        }
        result[index] = next;
    }
    result
}

fn is_shed_char(c: char) -> bool {
    matches!(
        c,
        ',' | '*'
            | '-'
            | '}'
            | '{'
            | '.'
            | ';'
            | ':'
            | '!'
            | ')'
            | ']'
            | '>'
            | '^'
            | '`'
            | '|'
            | '#'
            | crate::preproc::typography::WIKIDOT_LEFT_GUILLEMET_SENTINEL
            | crate::preproc::typography::WIKIDOT_RIGHT_GUILLEMET_SENTINEL
    )
}

fn is_shed_text(value: &str) -> bool {
    !value.is_empty() && value.chars().all(is_shed_char)
}

fn is_invisible_format_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{00ad}'
                | '\u{034f}'
                | '\u{061c}'
                | '\u{180e}'
                | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{2064}'
                | '\u{2066}'..='\u{206f}'
                | '\u{fe0f}'
                | '\u{feff}'
        )
}

fn has_shed_body_with_invisible_tail(value: &str) -> bool {
    let body = value.trim_end_matches(is_invisible_format_char);
    body.len() != value.len() && is_shed_text(body)
}

fn is_script_shed_text(value: &str) -> bool {
    !value.is_empty()
        && value.chars().all(|c| is_shed_char(c) || !c.is_ascii())
        && (!value.chars().any(|c| !c.is_ascii() && c.is_whitespace())
            || value.chars().any(|c| !c.is_ascii() && !c.is_whitespace()))
}

#[inline]
fn find_ascii_pair(bytes: &[u8], b0: u8, b1: u8) -> Option<usize> {
    let mut index = 0;
    while index + 1 < bytes.len() {
        if bytes[index] == b0 && bytes[index + 1] == b1 {
            return Some(index);
        }
        index += 1;
    }
    None
}

fn shed_text_pair_split<'a>(value: &'a str, marker: &str) -> Option<(&'a str, &'a str)> {
    if !is_script_shed_text(value) {
        return None;
    }
    let start = match marker.as_bytes() {
        [b0, b1] if b0.is_ascii() && b1.is_ascii() => {
            find_ascii_pair(value.as_bytes(), *b0, *b1)?
        }
        _ => value.find(marker)?,
    };
    Some((&value[..start], &value[start + marker.len()..]))
}

pub(crate) fn monospace_close_split(value: &str) -> Option<(&str, &str)> {
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'}' {
            index += 1;
            continue;
        }
        let run_end = index
            + bytes[index..]
                .iter()
                .take_while(|byte| **byte == b'}')
                .count();
        if run_end - index >= 2 {
            let before = &value[..index];
            if before.is_empty() || is_shed_text(before) {
                return Some((&value[..run_end - 2], &value[run_end..]));
            }
            return None;
        }
        index = run_end;
    }
    None
}

fn repair_script_split_close_pass<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    if !elements.iter().any(|element| {
        matches!(
            element,
            Element::Container(container)
                if matches!(
                    container.ctype(),
                    ContainerType::Superscript | ContainerType::Subscript
                )
        )
    }) {
        return false;
    }
    let mut output = Vec::with_capacity(elements.len());
    let mut changed = false;

    let mut iter = mem::take(elements).into_iter().peekable();
    while let Some(element) = iter.next() {
        let kind = match &element {
            Element::Container(container) => match container.ctype() {
                ContainerType::Superscript => FormatKind::Superscript,
                ContainerType::Subscript => FormatKind::Subscript,
                _ => {
                    output.push(element);
                    continue;
                }
            },
            _ => {
                output.push(element);
                continue;
            }
        };
        let (shell, mut children) =
            FormatShell::into_parts(element).expect("formatter index has a shell");
        match script_split_close(&children, kind) {
            Some(InlineSplitClose {
                index: child_index,
                prefix,
                suffix,
            }) => {
                let mut tail: Vec<Element<'t>> =
                    children.drain(child_index + 1..).collect();
                children.truncate(child_index);
                if !prefix.is_empty() {
                    children.push(Element::Text(Cow::Owned(prefix)));
                }
                output.push(shell.build(children));
                if !suffix.is_empty() {
                    output.push(Element::Text(Cow::Owned(suffix)));
                }
                output.append(&mut tail);
                let marker = kind.close_marker();
                if let Some(Element::Text(next_text)) = iter.next_if(|next| {
                    matches!(next, Element::Text(text) if text.starts_with(marker))
                }) {
                    let rest = &next_text[marker.len()..];
                    if !rest.is_empty() {
                        output.push(Element::Text(Cow::Owned(rest.to_string())));
                    }
                } else {
                    output.push(Element::Text(marker.into()));
                }
                changed = true;
            }
            None => output.push(shell.build(children)),
        }
    }

    *elements = output;
    changed
}

fn script_split_close(
    children: &[Element<'_>],
    kind: FormatKind,
) -> Option<InlineSplitClose> {
    let marker = kind.close_marker();
    let links = link_prefix_counts(children);
    for child_index in 1..children.len() {
        let Element::Text(value) = &children[child_index] else {
            continue;
        };
        let Some((prefix, suffix)) = shed_text_pair_split(value.as_ref(), marker) else {
            continue;
        };
        if prefix.is_empty() && element_ends_with_ascii_space(&children[child_index - 1])
        {
            continue;
        }
        if links[child_index] == links[0] {
            continue;
        }
        return Some(InlineSplitClose {
            index: child_index,
            prefix: prefix.to_string(),
            suffix: suffix.to_string(),
        });
    }
    None
}

fn repair_script_pairs_pass<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    if !elements
        .iter()
        .any(|element| is_exact_text(element, "^^") || is_exact_text(element, ",,"))
    {
        return false;
    }
    let mut input = take_elements(elements);
    let next_superscript = script_pair_candidates(&input, InlineFormatKind::Superscript);
    let next_subscript = script_pair_candidates(&input, InlineFormatKind::Subscript);
    let mut output = Vec::with_capacity(input.len());
    let mut changed = false;
    let mut index = 0;

    while index < input.len() {
        let (kind, candidates) = match input[index].as_ref() {
            Some(element) if is_exact_text(element, "^^") => {
                (InlineFormatKind::Superscript, &next_superscript)
            }
            Some(element) if is_exact_text(element, ",,") => {
                (InlineFormatKind::Subscript, &next_subscript)
            }
            _ => {
                output.push(take_element(&mut input, index));
                index += 1;
                continue;
            }
        };
        let Some(InlineSplitClose {
            index: close,
            prefix,
            suffix,
        }) = script_pair_close(&input, index, kind, candidates)
        else {
            output.push(take_element(&mut input, index));
            index += 1;
            continue;
        };
        discard_range(&mut input, index..index + 1);
        let mut contents = take_range(&mut input, index + 1..close);
        if !prefix.is_empty() {
            contents.push(Element::Text(Cow::Owned(prefix)));
        }
        discard_range(&mut input, close..close + 1);
        output.push(FormatShell::from_inline_kind(kind).build(contents));
        if !suffix.is_empty() {
            output.push(Element::Text(Cow::Owned(suffix)));
        }
        index = close + 1;
        changed = true;
    }

    *elements = output;
    changed
}

fn script_pair_candidates(
    input: &[Option<Element<'_>>],
    kind: InlineFormatKind,
) -> Vec<Option<usize>> {
    let marker = kind.close_marker();
    next_matching_indices(input, |index, element| {
        if index == 0 {
            return false;
        }
        let Element::Text(value) = element else {
            return false;
        };
        let Some((prefix, _)) = shed_text_pair_split(value.as_ref(), marker) else {
            return false;
        };
        !prefix.is_empty()
            || !input[index - 1]
                .as_ref()
                .is_some_and(|previous| element_ends_with_ascii_space(previous))
    })
}

fn shed_text_pair_at<'a>(
    element: &'a Element<'_>,
    marker: &str,
) -> Option<(&'a str, &'a str)> {
    let Element::Text(value) = element else {
        return None;
    };
    shed_text_pair_split(value.as_ref(), marker)
}

fn script_pair_close(
    input: &[Option<Element<'_>>],
    index: usize,
    kind: InlineFormatKind,
    next_candidates: &[Option<usize>],
) -> Option<InlineSplitClose> {
    let next = input.get(index + 1)?.as_ref()?;
    if element_starts_with_ascii_space(next) {
        return None;
    }
    let marker = kind.close_marker();
    let mut close = next_candidates.get(index + 1).copied().flatten()?;
    let mut pieces = shed_text_pair_at(input.get(close)?.as_ref()?, marker)?;
    if close == index + 1 && pieces.0.is_empty() {
        close = next_candidates.get(close + 1).copied().flatten()?;
        pieces = shed_text_pair_at(input.get(close)?.as_ref()?, marker)?;
    }
    if close >= index + 2
        && matches!(
            input.get(index + 1).and_then(|element| element.as_ref()),
            Some(Element::LineBreak)
        )
        && !input[index + 2..close]
            .iter()
            .flatten()
            .any(|element| matches!(element, Element::LineBreak))
    {
        return None;
    }
    Some(InlineSplitClose {
        index: close,
        prefix: pieces.0.to_string(),
        suffix: pieces.1.to_string(),
    })
}

fn repair_monospace_split_close_pass<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    if !elements.iter().any(|element| {
        matches!(
            element,
            Element::Container(container)
                if container.ctype() == ContainerType::Monospace
        )
    }) {
        return false;
    }
    let mut output = Vec::with_capacity(elements.len());
    let mut changed = false;

    for element in mem::take(elements) {
        let is_monospace = matches!(
            &element,
            Element::Container(container) if container.ctype() == ContainerType::Monospace
        );
        if !is_monospace {
            output.push(element);
            continue;
        }
        let (shell, mut children) =
            FormatShell::into_parts(element).expect("formatter index has a shell");
        match monospace_split_close(&children) {
            Some(InlineSplitClose {
                index: child_index,
                prefix,
                suffix,
            }) => {
                let mut tail: Vec<Element<'t>> =
                    children.drain(child_index + 1..).collect();
                children.truncate(child_index);
                if !prefix.is_empty() {
                    children.push(Element::Text(Cow::Owned(prefix)));
                }
                output.push(shell.build(children));
                if !suffix.is_empty() {
                    output.push(Element::Text(Cow::Owned(suffix)));
                }
                output.append(&mut tail);
                output.push(Element::Text(FormatKind::Monospace.close_marker().into()));
                changed = true;
            }
            None => output.push(shell.build(children)),
        }
    }

    *elements = output;
    changed
}

fn monospace_split_close(children: &[Element<'_>]) -> Option<InlineSplitClose> {
    if children.len() < 3 {
        return None;
    }
    let links = link_prefix_counts(children);
    for child_index in 1..children.len() - 1 {
        let Element::Text(value) = &children[child_index] else {
            continue;
        };
        let Some((prefix, suffix)) = monospace_close_split(value.as_ref()) else {
            continue;
        };
        if prefix.is_empty() && element_ends_with_ascii_space(&children[child_index - 1])
        {
            continue;
        }
        if links[child_index] == links[0] {
            continue;
        }
        return Some(InlineSplitClose {
            index: child_index,
            prefix: prefix.to_string(),
            suffix: suffix.to_string(),
        });
    }
    None
}

fn repair_monospace_link_close_pass<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    if !elements.iter().any(|element| is_exact_text(element, "{{")) {
        return false;
    }
    let mut input = take_elements(elements);
    let links = taken_link_prefix_counts(&input);
    let next_close = next_matching_indices(&input, |_, element| {
        text(element).is_some_and(|value| monospace_close_split(value).is_some())
    });
    let mut output = Vec::with_capacity(input.len());
    let mut changed = false;
    let mut index = 0;

    while index < input.len() {
        let is_opener = input[index]
            .as_ref()
            .is_some_and(|element| is_exact_text(element, "{{"));
        let close = is_opener
            .then(|| monospace_link_close(&input, index, &next_close))
            .flatten()
            .filter(|split| links[split.index] != links[index + 1]);
        let Some(InlineSplitClose {
            index: close,
            prefix,
            suffix,
        }) = close
        else {
            output.push(take_element(&mut input, index));
            index += 1;
            continue;
        };
        discard_range(&mut input, index..index + 1);
        let mut contents = take_range(&mut input, index + 1..close);
        let padding = take_leading_monospace_padding(&mut contents);
        discard_range(&mut input, close..close + 1);
        if !prefix.is_empty() {
            contents.push(Element::Text(Cow::Owned(prefix)));
        }
        if let Some(padding) = padding
            && !output
                .last()
                .is_some_and(|element| element_ends_with_ascii_space(element))
            && !output.is_empty()
        {
            output.push(padding);
        }
        output.push(monospace_shell().build(contents));
        if !suffix.is_empty() {
            output.push(Element::Text(Cow::Owned(suffix)));
        }
        index = close + 1;
        changed = true;
    }

    *elements = output;
    changed
}

fn monospace_link_close(
    input: &[Option<Element<'_>>],
    opener: usize,
    next_close: &[Option<usize>],
) -> Option<InlineSplitClose> {
    let index = next_close.get(opener + 1).copied().flatten()?;
    let element = input.get(index)?.as_ref()?;
    let (prefix, suffix) = monospace_close_split(text(element)?)?;
    Some(InlineSplitClose {
        index,
        prefix: prefix.to_string(),
        suffix: suffix.to_string(),
    })
}

fn take_leading_monospace_padding<'t>(
    contents: &mut Vec<Element<'t>>,
) -> Option<Element<'t>> {
    let is_padding = contents.first().is_some_and(|element| {
        text(element).is_some_and(|value| {
            !value.is_empty() && value.bytes().all(|byte| matches!(byte, b' ' | b'\t'))
        })
    });
    is_padding.then(|| contents.remove(0))
}

fn repair_wikidot_scheme_star_pass<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    let mut changed = false;
    let mut index = 1;

    while index < elements.len() {
        if let [
            Element::Text(value),
            Element::Link {
                link,
                label,
                target,
                ..
            },
        ] = &mut elements[index - 1..=index]
            && target.is_none()
            && matches!(label.as_ref(), LinkLabel::Url)
            && matches!(
                link.as_ref(),
                LinkLocation::Url(url) if is_wikidot_only_autolink_url(url)
            )
            && let Some(stripped) = value.strip_suffix('*')
        {
            let remove_empty_prefix = stripped.is_empty();
            *target = Some(AnchorTarget::NewTab);
            *value = Cow::Owned(stripped.to_owned());
            if remove_empty_prefix {
                elements.remove(index - 1);
                index -= 1;
            }
            changed = true;
        }
        index += 1;
    }

    changed
}

enum PairRole<'t> {
    FormatOpen(InlineFormatKind),
    FormatClose(InlineFormatKind),
    ColorOpen(Cow<'t, str>, bool),
    ColorClose,
    Drop,
    LiteralMarker(InlineFormatKind),
    LiteralText(&'static str),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProjItem<'a> {
    Text(&'a str),
    PartialLike,
    ScopeClose,
    Content,
    LineBreak,
    LineLeadingSpace,
    Barrier,
    EdgeOpen(InlineFormatKind),
    EdgeClose(InlineFormatKind),
    LinkContent,
    FormatEventOpen(InlineFormatKind),
    FormatEventClose(InlineFormatKind),
    ColorEventOpen,
    ColorEventClose,
    ColorEdgeOpen,
    ColorEdgeClose,
}

#[derive(Clone, Copy)]
enum Expansion {
    Format(InlineFormatKind),
    Color,
}

const EDGE_MARKERS: [InlineFormatKind; 4] = [
    InlineFormatKind::Bold,
    InlineFormatKind::Italics,
    InlineFormatKind::Underline,
    InlineFormatKind::Strikethrough,
];

const MARKER_TEXTS: [&str; 6] = ["**", "//", "__", "{{", "}}", "##"];
const MONO_EXPANSION_MARKER_TEXTS: [&str; 4] = ["**", "//", "__", "##"];

pub(crate) fn normalize_wikidot_bibliography<'t>(bibliography: &mut Bibliography<'t>) {
    let mut segments: Vec<&mut Vec<Element<'t>>> = bibliography
        .slice_mut()
        .iter_mut()
        .map(|(_, elements)| elements)
        .collect();
    normalize_segments(&mut segments, 0);
    for (_, elements) in bibliography.slice_mut() {
        strip_wikidot_internal_sentinel(elements);
    }
}

fn normalize_segment_container<'t>(element: &mut Element<'t>) {
    // Segments of a NATIVE list are that list's items: marker pairing
    // treats them as INSIDE the list's top-level chunk (live pairs a
    // marker from an item into the list's nested items), so the
    // projection seeds them with the group's own family scope instead
    // of the outside scope.
    let seed_scope = match element {
        Element::List {
            wikidot_explicit_block: false,
            ..
        } => 1,
        _ => 0,
    };
    if matches!(element, Element::Table(_)) {
        let padded = take_table_cell_edge_pads(element, 0);
        let mut segments = segment_vecs_mut(element);
        normalize_segments_padded(&mut segments, seed_scope, &padded);
        return;
    }
    let mut segments = segment_vecs_mut(element);
    normalize_segments(&mut segments, seed_scope);
}

fn take_table_cell_edge_pads(element: &mut Element<'_>, offset: usize) -> Vec<usize> {
    let Element::Table(table) = element else {
        return Vec::new();
    };
    let mut padded = Vec::new();
    let mut index = offset;
    for row in &mut table.rows {
        for cell in &mut row.cells {
            if cell
                .attributes
                .get()
                .contains_key(WIKIDOT_CELL_EDGE_LEAD_MARKER)
            {
                cell.attributes.remove(WIKIDOT_CELL_EDGE_LEAD_MARKER);
                padded.push(index);
            }
            index += 1;
        }
    }
    padded
}

/// When an advanced table's fostered tail (the text a cell splice ejects in
/// front of the table) contains the closer of a marker opened inside one of
/// the table's cells, live still pairs them: the opener's scope flows across
/// the cell's list items and the closer is consumed. The tail reaches this
/// point wrapped in contiguous trailing `WikidotFoster` partials, so join
/// those tails behind the cell segments (their source order) and let the
/// marker pairing see the whole span. Only the fosters immediately before
/// the table join; anything else (a block frame, genuine preceding text)
/// keeps the historical cells-only grouping.
fn normalize_segment_container_with_foster<'t>(
    preceding: &mut Vec<Element<'t>>,
    container: &mut Element<'t>,
) -> bool {
    let Element::Table(table) = &container else {
        return false;
    };
    if table.table_type != TableType::Advanced {
        return false;
    }
    let mut run_start = preceding.len();
    while run_start > 0
        && matches!(
            preceding[run_start - 1],
            Element::Partial(PartialElement::WikidotFoster(_)) | Element::LineBreak
        )
    {
        run_start -= 1;
    }
    let fosters = preceding
        .iter()
        .skip(run_start)
        .filter(|element| {
            matches!(element, Element::Partial(PartialElement::WikidotFoster(_)))
        })
        .count();
    if fosters == 0 {
        return false;
    }
    let mut fosters_split: Vec<Element<'t>> = preceding.split_off(run_start);
    let mut segments = segment_vecs_mut(container);
    let cell_count = segments.len();
    for foster in fosters_split.iter_mut() {
        if let Element::Partial(PartialElement::WikidotFoster(tail)) = foster {
            segments.push(tail);
        }
    }
    if !segments
        .iter()
        .any(|segment| stream_has_pairing_material(segment))
    {
        for element in &mut fosters_split {
            visit_children_mut(element, &mut normalize_sequence);
        }
        preceding.append(&mut fosters_split);
        normalize_segment_container(container);
        return true;
    }
    normalize_segments_foster_join(&mut segments, cell_count);
    preceding.append(&mut fosters_split);
    true
}

fn normalize_segments<'t>(segments: &mut [&mut Vec<Element<'t>>], seed_scope: usize) {
    normalize_segments_inner(segments, None, seed_scope, &[]);
}

fn normalize_segments_with_tail_pad<'t>(
    segments: &mut [&mut Vec<Element<'t>>],
    seed_scope: usize,
    tail_pad_segment: Option<usize>,
) {
    let padded: Vec<usize> = tail_pad_segment.into_iter().collect();
    normalize_segments_inner(segments, None, seed_scope, &padded);
}

fn normalize_segments_padded<'t>(
    segments: &mut [&mut Vec<Element<'t>>],
    seed_scope: usize,
    padded_segments: &[usize],
) {
    normalize_segments_inner(segments, None, seed_scope, padded_segments);
}

fn normalize_segments_foster_join<'t>(
    segments: &mut [&mut Vec<Element<'t>>],
    cell_count: usize,
) {
    normalize_segments_inner(segments, Some(cell_count), 0, &[]);
}

fn normalize_segments_inner<'t>(
    segments: &mut [&mut Vec<Element<'t>>],
    foster_first_segment: Option<usize>,
    seed_scope: usize,
    padded_segments: &[usize],
) {
    for _ in 0..MAX_NORMALIZATION_PASSES {
        let mut changed = match foster_first_segment {
            Some(first) => repair_literal_marker_pairs_segments_with_foster(
                segments, false, first, seed_scope,
            ),
            None => repair_literal_marker_pairs_segments(
                segments,
                false,
                seed_scope,
                padded_segments,
            ),
        };
        changed |= repair_dash_runs_segments(segments, padded_segments);
        for segment in segments.iter_mut() {
            changed |= normalize_sequence_passes(segment, false);
        }
        if !changed {
            break;
        }
    }
    for segment in segments.iter_mut() {
        hoist_kept_leading_space_pass(segment);
        normalize_sequence_children(segment);
        lower_dash_runs(segment);
        substitute_number_unit_spaces(segment);
        substitute_ellipses(segment);
    }
}

fn segment_vecs_mut<'a, 't>(
    element: &'a mut Element<'t>,
) -> Vec<&'a mut Vec<Element<'t>>> {
    let mut segments = Vec::new();
    match element {
        Element::List { items, .. } => collect_list_segments(items, &mut segments),
        Element::DefinitionList(items) => {
            for item in items {
                segments.push(&mut item.key_elements);
                segments.push(&mut item.value_elements);
            }
        }
        Element::Table(table) => {
            for row in &mut table.rows {
                for cell in &mut row.cells {
                    segments.push(table_cell_segment(&mut cell.elements));
                }
            }
        }
        _ => {}
    }
    segments
}

fn collect_list_segments<'a, 't>(
    items: &'a mut [ListItem<'t>],
    segments: &mut Vec<&'a mut Vec<Element<'t>>>,
) {
    for item in items {
        match item {
            ListItem::Elements { elements, .. } => segments.push(elements),
            ListItem::SubList { element } => {
                if let Element::List { items, .. } = &mut **element {
                    collect_list_segments(items, segments);
                }
            }
        }
    }
}

fn table_cell_segment<'a, 't>(
    elements: &'a mut Vec<Element<'t>>,
) -> &'a mut Vec<Element<'t>> {
    if let [Element::Container(container)] = elements.as_mut_slice()
        && container.ctype() == ContainerType::Paragraph
    {
        container.elements_mut()
    } else {
        elements
    }
}

#[derive(Clone, Copy, Default)]
struct ProjFlagCtx {
    in_native_list: bool,
    explicit_item_has_native: Option<bool>,
    /// Identity of the native-list chunk (0 = outside every native list).
    /// A native list's chunk is its whole nesting family: nested lists
    /// inside its items inherit the same scope (live pairs a marker from
    /// an item into its own nested list's items), and only entering a
    /// native list from outside starts a new chunk. Pairing across items
    /// is only performed within ONE native-list chunk: markers outside a
    /// native list do not pair with markers inside it. Explicit lists are
    /// transparent to the chunk.
    list_scope: usize,
    next_list_scope: usize,
}

#[derive(Clone, Copy)]
struct ProjFlags {
    in_native_list: bool,
    explicit_item_has_native: Option<bool>,
    list_scope: usize,
}

struct ProjSink<'b, 'el> {
    projection: &'b mut Vec<ProjItem<'el>>,
    flags: Option<&'b mut Vec<ProjFlags>>,
}

impl<'b, 'el> ProjSink<'b, 'el> {
    fn push(&mut self, item: ProjItem<'el>, ctx: &ProjFlagCtx) {
        if let Some(flags) = &mut self.flags {
            flags.push(ProjFlags {
                in_native_list: ctx.in_native_list,
                explicit_item_has_native: ctx.explicit_item_has_native,
                list_scope: ctx.list_scope,
            });
        }
        self.projection.push(item);
    }
}

fn project_marker_stream<'a, 't>(
    elements: &'a [Element<'t>],
    sink: &mut ProjSink<'_, 'a>,
    ctx: &mut ProjFlagCtx,
) {
    for element in elements {
        match element {
            Element::List {
                wikidot_explicit_block,
                items,
                ..
            } => {
                let saved_scope = ctx.list_scope;
                // The pairing chunk of a native list is its whole
                // nesting family: nested lists inside its items inherit
                // the same scope (live pairs a marker from an item into
                // its own nested list's items), and only entering a
                // native list from outside starts a new chunk.
                if !*wikidot_explicit_block && ctx.list_scope == 0 {
                    ctx.next_list_scope += 1;
                    ctx.list_scope = ctx.next_list_scope;
                }
                for item in items.iter() {
                    match item {
                        ListItem::Elements { elements, .. } => {
                            let saved_native = ctx.in_native_list;
                            let saved_explicit = ctx.explicit_item_has_native;
                            if *wikidot_explicit_block {
                                ctx.explicit_item_has_native = Some(
                                    elements.iter().any(crate::parsing::inline_scope::subtree_contains_native_list),
                                );
                            } else {
                                ctx.in_native_list = true;
                            }
                            project_marker_stream(elements, sink, ctx);
                            ctx.in_native_list = saved_native;
                            ctx.explicit_item_has_native = saved_explicit;
                        }
                        ListItem::SubList { element } => {
                            project_marker_stream(
                                std::slice::from_ref(element.as_ref()),
                                sink,
                                ctx,
                            );
                        }
                    }
                }
                ctx.list_scope = saved_scope;
            }
            _ => project_marker_sequence(std::slice::from_ref(element), sink, ctx),
        }
    }
}

fn apply_marker_stream<'t>(
    elements: Vec<Element<'t>>,
    roles: &[Option<PairRole<'t>>],
    cursor: &mut usize,
) -> Vec<Element<'t>> {
    let mut output = Vec::with_capacity(elements.len());
    let mut run: Vec<Element<'t>> = Vec::new();
    for element in elements {
        if matches!(element, Element::List { .. }) {
            if !run.is_empty() {
                output.extend(apply_marker_roles(
                    std::mem::take(&mut run),
                    roles,
                    cursor,
                ));
            }
            output.push(apply_marker_stream_list(element, roles, cursor));
        } else {
            run.push(element);
        }
    }
    if !run.is_empty() {
        output.extend(apply_marker_roles(run, roles, cursor));
    }
    output
}

fn apply_marker_stream_list<'t>(
    element: Element<'t>,
    roles: &[Option<PairRole<'t>>],
    cursor: &mut usize,
) -> Element<'t> {
    match element {
        Element::List {
            ltype,
            attributes,
            items,
            wikidot_explicit_block,
            wikidot_marker_head_spawn,
            wikidot_unclosed,
        } => Element::List {
            ltype,
            attributes,
            wikidot_explicit_block,
            wikidot_marker_head_spawn,
            wikidot_unclosed,
            items: items
                .into_iter()
                .map(|item| match item {
                    ListItem::Elements {
                        attributes,
                        elements,
                    } => ListItem::Elements {
                        attributes,
                        elements: Box::new(apply_marker_stream(*elements, roles, cursor)),
                    },
                    ListItem::SubList { element } => ListItem::SubList {
                        element: Box::new(apply_marker_stream_list(
                            *element, roles, cursor,
                        )),
                    },
                })
                .collect::<Vec<_>>()
                .into(),
        },
        _ => element,
    }
}

fn stream_has_pairing_material(elements: &[Element<'_>]) -> bool {
    elements.iter().any(|element| match element {
        Element::List { items, .. } => items.iter().any(|item| match item {
            ListItem::Elements { elements, .. } => stream_has_pairing_material(elements),
            ListItem::SubList { element } => {
                stream_has_pairing_material(std::slice::from_ref(element.as_ref()))
            }
        }),
        _ => stream_marker_text_family(element),
    })
}

fn stream_marker_text_family(element: &Element<'_>) -> bool {
    if sequence_has_pairing_material(std::slice::from_ref(element)) {
        return true;
    }
    matches!(element, Element::Text(value) if matches!(value.as_ref(), "--" | ",," | "^^"))
}

const DASH_SEGMENT_GUARD: char = '\u{2}';

fn dash_segment_placeholder<'t>() -> Element<'t> {
    Element::Container(Box::new(Container::new(
        ContainerType::Italics,
        vec![Element::Text(Cow::Borrowed("\u{FFFC}"))],
        AttributeMap::new(),
    )))
}

fn dash_segment_guard<'t>() -> Element<'t> {
    Element::Text(Cow::Borrowed("\u{2}"))
}

fn is_dash_segment_placeholder(element: &Element<'_>) -> bool {
    match element {
        Element::Text(text) => text.as_ref() == "\u{2}",
        Element::Container(container) => {
            container.ctype() == ContainerType::Italics
                && container.attributes().get().is_empty()
                && match container.elements() {
                    [Element::Text(text)] => text.as_ref() == "\u{FFFC}",
                    _ => false,
                }
        }
        _ => false,
    }
}

fn repair_dash_runs_segments<'t>(
    segments: &mut [&mut Vec<Element<'t>>],
    padded_segments: &[usize],
) -> bool {
    if segments.len() < 2
        || !segments
            .iter()
            .any(|segment| segment.iter().any(subtree_has_dash_pair))
    {
        return false;
    }
    release_item_leading_strike_for_earlier_dash(segments);
    let mut joined: Vec<Element<'t>> = Vec::new();
    let mut placeholders: Vec<usize> = Vec::new();
    for (index, segment) in segments.iter_mut().enumerate() {
        if index > 0 {
            placeholders.push(joined.len());
            if padded_segments.binary_search(&index).is_ok() {
                joined.push(dash_segment_guard());
            } else {
                joined.push(dash_segment_placeholder());
            }
        }
        joined.append(segment);
    }
    let mut changed = truncate_dash_run_containers(&mut joined);
    let paired = pair_crossing_dash_runs(&mut joined, &placeholders);
    changed |= paired;
    let mut split: Vec<Vec<Element<'t>>> =
        (0..segments.len()).map(|_| Vec::new()).collect();
    split_dash_joined(joined, &mut split);
    if paired {
        strip_crossed_dash_closer_space(&mut split);
    }
    for (segment, elements) in segments.iter_mut().zip(split) {
        **segment = elements;
    }
    changed
}

fn strip_crossed_dash_closer_space<'t>(split: &mut [Vec<Element<'t>>]) {
    for index in 0..split.len() {
        let close_then_space = split[index].first().is_some_and(is_strike_close)
            && split[index].get(1).is_some_and(is_ascii_space_text);
        if close_then_space {
            split[index].remove(1);
            continue;
        }
        let space_after_previous_close = index > 0
            && split[index - 1].last().is_some_and(is_strike_close)
            && split[index].first().is_some_and(is_ascii_space_text);
        if space_after_previous_close {
            split[index].remove(0);
        }
    }
}

fn segment_has_unmatched_dash_opener(segment: &[Element<'_>]) -> bool {
    let mut index = 0;
    let mut unmatched = false;
    while index < segment.len() {
        let scan = build_dash_scan(&|i| segment.get(i), segment.len(), index, true);
        if scan.end == index {
            index += 1;
            continue;
        }
        let pairs = dash_stream_pairs(&scan.stream);
        unmatched = dash_stream_has_unmatched_opener(&scan.stream, &pairs);
        index = scan.end;
    }
    unmatched
}

fn release_item_leading_strike_for_earlier_dash<'t>(
    segments: &mut [&mut Vec<Element<'t>>],
) {
    let mut earlier_dash = false;
    for segment in segments.iter_mut() {
        if earlier_dash {
            let mut strike_pos = None;
            for (index, element) in segment.iter().enumerate() {
                if is_plain_strike(element) {
                    strike_pos = Some(index);
                    break;
                }
                if subtree_has_dash_pair(element) {
                    break;
                }
            }
            if let Some(pos) = strike_pos {
                let strike = segment.remove(pos);
                let (_, children) =
                    FormatShell::into_parts(strike).expect("plain strike has a body");
                let tail = segment.split_off(pos);
                segment.push(Element::Text(Cow::Borrowed("--")));
                segment.extend(children);
                segment.push(Element::Text(Cow::Borrowed("--")));
                segment.extend(tail);
                earlier_dash = false;
            } else if segment.first().is_some_and(is_dash_text)
                || segment.iter().any(subtree_has_dash_pair)
            {
                earlier_dash = false;
            }
        }
        if segment.last().is_some_and(is_dash_text)
            || segment_has_unmatched_dash_opener(segment)
        {
            earlier_dash = true;
        }
    }
}

fn is_dash_text(element: &Element<'_>) -> bool {
    matches!(element, Element::Text(text) if text.as_ref() == "--")
}

fn is_strike_close(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Partial(PartialElement::InlineFormatClose(
            InlineFormatKind::Strikethrough,
        ))
    )
}

fn is_ascii_space_text(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Text(text)
            if !text.is_empty() && text.bytes().all(|byte| byte == b' ' || byte == b'\t')
    )
}

fn pair_crossing_dash_runs<'t>(
    elements: &mut Vec<Element<'t>>,
    placeholders: &[usize],
) -> bool {
    let mut input = take_elements(elements);
    let mut output = Vec::with_capacity(input.len());
    let mut changed = false;
    let mut index = 0;

    while index < input.len() {
        let scan = build_dash_scan(
            &|element_index| {
                input
                    .get(element_index)
                    .and_then(|element| element.as_ref())
            },
            input.len(),
            index,
            // A link is one atom. A `--` after the link still pairs with a
            // later list item, which is what live does.
            true,
        );
        if scan.end == index {
            output.push(take_element(&mut input, index));
            index += 1;
            continue;
        }
        let boundary_positions: Vec<usize> = scan
            .units
            .iter()
            .filter_map(|unit| match unit {
                DashScanUnit::Atom { element, pos } if placeholders.contains(element) => {
                    Some(*pos)
                }
                DashScanUnit::Text { element, start, .. }
                    if placeholders.contains(element) =>
                {
                    Some(*start)
                }
                _ => None,
            })
            .collect();
        let pairs: Vec<(usize, usize)> = dash_stream_pairs(&scan.stream)
            .into_iter()
            .filter(|&(open, close)| {
                boundary_positions
                    .iter()
                    .any(|&pos| open < pos && pos < close)
            })
            .collect();
        if pairs.is_empty() {
            for element_index in index..scan.end {
                output.push(take_element(&mut input, element_index));
            }
            index = scan.end;
            continue;
        }
        changed = true;
        emit_dash_pairs(&mut input, &scan, &pairs, &mut output);
        index = scan.end;
    }

    *elements = output;
    changed
}

fn split_dash_joined<'t>(joined: Vec<Element<'t>>, segments: &mut [Vec<Element<'t>>]) {
    let mut current = 0;
    for element in joined {
        if is_dash_segment_placeholder(&element) {
            current += 1;
            continue;
        }
        match element {
            Element::Container(container)
                if container.ctype() == ContainerType::Strikethrough
                    && container.elements().iter().any(is_dash_segment_placeholder) =>
            {
                let children = Vec::from(*container);
                let mut pieces: Vec<Vec<Element<'t>>> = vec![Vec::new()];
                for child in children {
                    if is_dash_segment_placeholder(&child) {
                        pieces.push(Vec::new());
                    } else {
                        pieces.last_mut().expect("piece exists").push(child);
                    }
                }
                let last = pieces.len() - 1;
                for (index, piece) in pieces.into_iter().enumerate() {
                    let target = &mut segments[current + index];
                    if index == 0 {
                        target.push(Element::Partial(PartialElement::InlineFormatOpen(
                            InlineFormatKind::Strikethrough,
                        )));
                    }
                    target.extend(piece);
                    if index == last {
                        target.push(Element::Partial(PartialElement::InlineFormatClose(
                            InlineFormatKind::Strikethrough,
                        )));
                    }
                }
                current += last;
            }
            element => segments[current].push(element),
        }
    }
}

fn repair_literal_marker_pairs_segments<'t>(
    segments: &mut [&mut Vec<Element<'t>>],
    inside_monospace: bool,
    seed_scope: usize,
    padded_segments: &[usize],
) -> bool {
    if !segments
        .iter()
        .any(|segment| stream_has_pairing_material(segment))
    {
        return false;
    }
    let mut originals: Vec<Vec<Element<'t>>> = Vec::with_capacity(segments.len());
    for segment in segments.iter_mut() {
        originals.push(
            take_elements(segment)
                .into_iter()
                .map(Option::unwrap)
                .collect(),
        );
    }
    let mut projection = Vec::new();
    let mut flags = Vec::new();
    let mut ranges = Vec::with_capacity(originals.len());
    let mut next_scope = seed_scope;
    for original in &originals {
        let start = projection.len();
        {
            let mut sink = ProjSink {
                projection: &mut projection,
                flags: Some(&mut flags),
            };
            let mut ctx = ProjFlagCtx {
                next_list_scope: next_scope,
                list_scope: seed_scope,
                ..ProjFlagCtx::default()
            };
            project_marker_stream(original, &mut sink, &mut ctx);
            next_scope = ctx.next_list_scope;
        }
        ranges.push((start, projection.len()));
    }
    let segment_starts: Vec<usize> =
        ranges.iter().skip(1).map(|(start, _)| *start).collect();
    let padded_starts: Vec<usize> = padded_segments
        .iter()
        .filter_map(|&segment| ranges.get(segment))
        .filter_map(|(start, end)| {
            let mut index = *start;
            while index < *end
                && matches!(&projection[index], ProjItem::Text(value) if value.trim().is_empty())
            {
                index += 1;
            }
            (index < *end).then_some(index)
        })
        .collect();
    let segment_ctx = PairSegmentCtx {
        starts: &segment_starts,
        padded_starts: &padded_starts,
    };
    let mut roles: Vec<Option<PairRole<'t>>> = Vec::new();
    roles.resize_with(projection.len(), || None);
    let mut found = false;
    for kind in EDGE_MARKERS {
        found |= pair_symmetric_markers(
            &projection,
            &mut roles,
            kind,
            kind == InlineFormatKind::Strikethrough,
            None,
            None,
            PairScopes {
                flags: Some(&flags),
                segments: segment_ctx,
            },
        );
    }
    // Script formats cross items the same way (live pairs them across
    // nesting), but they are not EDGE_MARKERS: their containers are not
    // re-paired as marker edges.
    for kind in [InlineFormatKind::Subscript, InlineFormatKind::Superscript] {
        found |= pair_symmetric_markers(
            &projection,
            &mut roles,
            kind,
            false,
            None,
            None,
            PairScopes {
                flags: Some(&flags),
                segments: segment_ctx,
            },
        );
    }
    if !inside_monospace {
        found |= pair_monospace_markers(
            &projection,
            &mut roles,
            None,
            Some(&flags),
            None,
            segment_ctx,
        );
    }
    found |= pair_color_markers(&projection, &mut roles, segment_ctx);
    if !found {
        for (segment, original) in segments.iter_mut().zip(originals) {
            **segment = original;
        }
        return false;
    }
    let mut cursor = 0;
    for (segment, original) in segments.iter_mut().zip(originals) {
        **segment = apply_marker_stream(original, &roles, &mut cursor);
    }
    debug_assert_eq!(cursor, roles.len());
    true
}

fn repair_literal_marker_pairs_segments_with_foster<'t>(
    segments: &mut [&mut Vec<Element<'t>>],
    inside_monospace: bool,
    foster_first_segment: usize,
    seed_scope: usize,
) -> bool {
    if !segments
        .iter()
        .any(|segment| stream_has_pairing_material(segment))
    {
        return false;
    }
    let mut originals: Vec<Vec<Element<'t>>> = Vec::with_capacity(segments.len());
    for segment in segments.iter_mut() {
        originals.push(
            take_elements(segment)
                .into_iter()
                .map(Option::unwrap)
                .collect(),
        );
    }
    let mut projection = Vec::new();
    let mut flags = Vec::new();
    let mut ranges = Vec::with_capacity(originals.len());
    let mut next_scope = seed_scope;
    for original in &originals {
        let start = projection.len();
        {
            let mut sink = ProjSink {
                projection: &mut projection,
                flags: Some(&mut flags),
            };
            let mut ctx = ProjFlagCtx {
                next_list_scope: next_scope,
                list_scope: seed_scope,
                ..ProjFlagCtx::default()
            };
            project_marker_stream(original, &mut sink, &mut ctx);
            next_scope = ctx.next_list_scope;
        }
        ranges.push((start, projection.len()));
    }
    let foster_start = ranges
        .get(foster_first_segment)
        .map_or(projection.len(), |(start, _)| *start);
    let mut roles: Vec<Option<PairRole<'t>>> = Vec::new();
    roles.resize_with(projection.len(), || None);
    let mut found = false;
    let mut pairs: Vec<(usize, usize, InlineFormatKind)> = Vec::new();
    for kind in EDGE_MARKERS {
        found |= pair_symmetric_markers(
            &projection,
            &mut roles,
            kind,
            kind == InlineFormatKind::Strikethrough,
            Some(&mut pairs),
            Some(foster_start),
            PairScopes {
                flags: Some(&flags),
                ..Default::default()
            },
        );
    }
    // Script formats cross items and the splice the same way (live
    // pairs them across nesting and into the fostered tail).
    for kind in [InlineFormatKind::Subscript, InlineFormatKind::Superscript] {
        found |= pair_symmetric_markers(
            &projection,
            &mut roles,
            kind,
            false,
            Some(&mut pairs),
            Some(foster_start),
            PairScopes {
                flags: Some(&flags),
                ..Default::default()
            },
        );
    }
    if !inside_monospace {
        found |= pair_monospace_markers(
            &projection,
            &mut roles,
            Some(&mut pairs),
            Some(&flags),
            Some(foster_start),
            PairSegmentCtx::default(),
        );
    }
    found |= pair_color_markers(&projection, &mut roles, PairSegmentCtx::default());
    if !found {
        for (segment, original) in segments.iter_mut().zip(originals) {
            **segment = original;
        }
        return false;
    }
    // On the foster path a marker pair whose closer lives in the fostered
    // tail (source-after the cells) cannot be kept as open/close partials:
    // lowering walks the tail before the table, so it would never see the
    // opener first. Live still consumes the closer and keeps the scope
    // flowing across the cell's list items, so instead the closer marker is
    // dropped and a close partial is appended at the end of the cell
    // segment the opener lives in. Pairs whose opener does not satisfy the
    // cell-list context (live's rule: the opener must be inside a native
    // list, or inside an explicit-list item with no native list) revert to
    // literal, exactly as if the tail had never joined the segment group.
    let mut spliced_closes: Vec<(InlineFormatKind, usize)> = Vec::new();
    for (open, close, kind) in &pairs {
        if *close < foster_start || *open >= foster_start {
            continue;
        }
        if !matches!(projection[*open], ProjItem::Text(_)) {
            roles[*open] = None;
            roles[*close] = None;
            continue;
        }
        let flag = flags[*open];
        // Live's cell-list context: the opener must live inside an
        // explicit-list item in the cell (the li body is the pairing
        // chunk), either inside a native list there or in an item with no
        // native list at all. A native list directly in the cell is
        // truncated by the cell splice before the tail starts, so its
        // opener has no explicit context and stays literal.
        let opener_in_cell_list_context = flag.explicit_item_has_native.is_some()
            && (flag.in_native_list || flag.explicit_item_has_native == Some(false));
        let flow_broken = flag.list_scope != 0
            && projection[*open + 1..foster_start].iter().enumerate().any(
                |(offset, item)| {
                    let index_in_stream = *open + 1 + offset;
                    flags[index_in_stream].list_scope == 0
                        && matches!(
                            item,
                            ProjItem::Text(value) if !value.trim().is_empty()
                        )
                },
            );
        // And no pair opens outside a native list into a closer that
        // sits inside one (#1219's barrier for foster-crossing pairs):
        // the spliced bare-tail shapes whose closer is a single line
        // inside a fostered real list (splice-bare-close-list's
        // `* **` line) deploy their marker inside the fostered list
        // block, which live never pairs across.
        let closer_in_native_list =
            flags[*close].in_native_list && !flags[*open].in_native_list;
        if opener_in_cell_list_context && !flow_broken && !closer_in_native_list {
            roles[*close] = Some(PairRole::Drop);
            spliced_closes.push((*kind, *open));
        } else {
            roles[*open] = None;
            roles[*close] = None;
        }
    }
    let mut cursor = 0;
    for (segment, original) in segments.iter_mut().zip(originals) {
        **segment = apply_marker_stream(original, &roles, &mut cursor);
    }
    debug_assert_eq!(cursor, roles.len());
    for (kind, open) in spliced_closes {
        let segment_index = ranges
            .iter()
            .position(|(start, end)| open >= *start && open < *end)
            .expect("pair open index is inside a segment range");
        trim_list_end_space(segments[segment_index]);
        // The break after the spliced item's last line is the splice's
        // structural item-close break (live splicenolist `<strong>x</strong>`);
        // it belongs to the spliced li, not to the scope it wraps.
        trim_item_close_break(segments[segment_index]);
        segments[segment_index]
            .push(Element::Partial(PartialElement::InlineFormatClose(kind)));
    }
    true
}

/// The spliced closer's scope ends at the cell end, which is the end of the
/// list the splice cut. Live eats the whitespace text at the end of the cut
/// item (the space before the splice token), so the scope it wraps does not
/// carry that trailing space.
fn trim_list_end_space(elements: &mut Vec<Element<'_>>) {
    match elements.last_mut() {
        Some(Element::Text(text)) => {
            let trimmed_len = text.trim_end_matches([' ', '\t']).len();
            if trimmed_len == 0 {
                elements.pop();
                trim_list_end_space(elements);
            } else if trimmed_len < text.len() {
                *text = Cow::Owned(text[..trimmed_len].to_owned());
            }
        }
        Some(Element::List { items, .. }) => trim_list_end_space_items(items),
        _ => {}
    }
}

fn trim_list_end_space_items(items: &mut [ListItem<'_>]) {
    match items.last_mut() {
        Some(ListItem::Elements { elements, .. }) => trim_list_end_space(elements),
        Some(ListItem::SubList { element }) => {
            if let Element::List { items, .. } = &mut **element {
                trim_list_end_space_items(items);
            }
        }
        _ => {}
    }
}

/// Pop one trailing item-close line break at the end of the final item
/// path, mirroring `trim_list_end_space`'s walk: live splicenolist
/// shows the break after the spliced item's last line belongs to the
/// splice, not to the scope it wraps (`<strong>x</strong>`).
fn trim_item_close_break(elements: &mut Vec<Element<'_>>) {
    match elements.last_mut() {
        Some(Element::LineBreak) => {
            elements.pop();
        }
        Some(Element::List { items, .. }) => trim_item_close_break_items(items),
        _ => {}
    }
}

fn trim_item_close_break_items(items: &mut [ListItem<'_>]) {
    match items.last_mut() {
        Some(ListItem::Elements { elements, .. }) => trim_item_close_break(elements),
        Some(ListItem::SubList { element }) => {
            if let Element::List { items, .. } = &mut **element {
                trim_item_close_break_items(items);
            }
        }
        _ => {}
    }
}

fn repair_literal_marker_pairs_pass<'t>(
    elements: &mut Vec<Element<'t>>,
    inside_monospace: bool,
) -> bool {
    if !sequence_has_pairing_material(elements) {
        return false;
    }
    let mut projection = Vec::new();
    let mut sink = ProjSink {
        projection: &mut projection,
        flags: None,
    };
    let ctx = ProjFlagCtx::default();
    project_marker_sequence(elements, &mut sink, &ctx);
    let mut roles: Vec<Option<PairRole<'t>>> = Vec::new();
    roles.resize_with(projection.len(), || None);
    let mut found = false;
    for kind in EDGE_MARKERS {
        found |= pair_symmetric_markers(
            &projection,
            &mut roles,
            kind,
            kind == InlineFormatKind::Strikethrough,
            None,
            None,
            PairScopes::default(),
        );
    }
    if !inside_monospace {
        found |= pair_monospace_markers(
            &projection,
            &mut roles,
            None,
            None,
            None,
            PairSegmentCtx::default(),
        );
    }
    found |= pair_color_markers(&projection, &mut roles, PairSegmentCtx::default());
    drop(projection);
    if !found {
        return false;
    }
    let original = mem::take(elements);
    let mut cursor = 0;
    let output = apply_marker_roles(original, &roles, &mut cursor);
    debug_assert_eq!(cursor, roles.len());
    *elements = output;
    true
}

fn sequence_has_pairing_material(elements: &[Element<'_>]) -> bool {
    elements.iter().any(|element| {
        matches!(element, Element::Text(value) if MARKER_TEXTS.contains(&value.as_ref()))
            || formatter_children(element).is_some()
    })
}

fn project_marker_sequence<'a, 't>(
    elements: &'a [Element<'t>],
    sink: &mut ProjSink<'_, 'a>,
    ctx: &ProjFlagCtx,
) {
    for element in elements {
        if let Some(expansion) = expansion_of(element) {
            let children = formatter_children(element)
                .expect("expansion requires formatter children");
            match expansion {
                Expansion::Format(kind) if EDGE_MARKERS.contains(&kind) => {
                    sink.push(ProjItem::EdgeOpen(kind), ctx);
                    project_marker_sequence(children, sink, ctx);
                    sink.push(ProjItem::EdgeClose(kind), ctx);
                }
                Expansion::Color => {
                    sink.push(ProjItem::ColorEdgeOpen, ctx);
                    project_marker_sequence(children, sink, ctx);
                    sink.push(ProjItem::ColorEdgeClose, ctx);
                }
                _ => {
                    sink.push(ProjItem::PartialLike, ctx);
                    project_marker_sequence(children, sink, ctx);
                    sink.push(ProjItem::PartialLike, ctx);
                }
            }
        } else if pairing_barrier(element) {
            sink.push(ProjItem::Barrier, ctx);
        } else {
            match element {
                Element::Text(value) => sink.push(ProjItem::Text(value), ctx),
                Element::LineBreak => sink.push(ProjItem::LineBreak, ctx),
                Element::Delayed(delayed) if delayed.is_wikidot_line_leading_space() => {
                    sink.push(ProjItem::LineLeadingSpace, ctx)
                }
                Element::Partial(partial) => sink.push(
                    match partial {
                        PartialElement::InlineFormatOpen(kind) => {
                            ProjItem::FormatEventOpen(*kind)
                        }
                        PartialElement::InlineFormatClose(kind) => {
                            ProjItem::FormatEventClose(*kind)
                        }
                        PartialElement::InlineColorOpen(..) => ProjItem::ColorEventOpen,
                        PartialElement::InlineColorClose => ProjItem::ColorEventClose,
                        PartialElement::InlineSpanClose(_)
                        | PartialElement::InlineSizeClose(_) => ProjItem::ScopeClose,
                        _ => ProjItem::PartialLike,
                    },
                    ctx,
                ),
                _ if element_contains_link(element) => {
                    sink.push(ProjItem::LinkContent, ctx)
                }
                _ => sink.push(ProjItem::Content, ctx),
            }
        }
    }
}

fn apply_marker_roles<'t>(
    elements: Vec<Element<'t>>,
    roles: &[Option<PairRole<'t>>],
    cursor: &mut usize,
) -> Vec<Element<'t>> {
    let mut output = Vec::with_capacity(elements.len());
    for element in elements {
        if let Some(expansion) = expansion_of(&element) {
            let (shell, children) = match FormatShell::into_parts(element) {
                Ok(parts) => parts,
                Err(_) => unreachable!("expansion requires a formatter shell"),
            };
            let open_index = *cursor;
            *cursor += 1;
            let children = apply_marker_roles(children, roles, cursor);
            let close_index = *cursor;
            *cursor += 1;
            let subtree_changed =
                roles[open_index..=close_index].iter().any(Option::is_some);
            if !subtree_changed {
                output.push(shell.build(children));
                continue;
            }
            push_edge_replacement(
                &mut output,
                &roles[open_index],
                expansion,
                &shell,
                true,
            );
            output.extend(children);
            push_edge_replacement(
                &mut output,
                &roles[close_index],
                expansion,
                &shell,
                false,
            );
            continue;
        }
        let index = *cursor;
        *cursor += 1;
        match &roles[index] {
            None | Some(PairRole::LiteralMarker(_)) => output.push(element),
            Some(PairRole::FormatOpen(kind)) => {
                output.push(Element::Partial(PartialElement::InlineFormatOpen(*kind)));
            }
            Some(PairRole::FormatClose(kind)) => {
                output.push(Element::Partial(PartialElement::InlineFormatClose(*kind)));
            }
            Some(PairRole::ColorOpen(color, background)) => {
                output.push(Element::Partial(PartialElement::InlineColorOpen(
                    Box::new(color.clone()),
                    *background,
                )));
            }
            Some(PairRole::ColorClose) => {
                output.push(Element::Partial(PartialElement::InlineColorClose));
            }
            Some(PairRole::LiteralText(text)) => {
                output.push(Element::Text(Cow::Borrowed(text)));
            }
            Some(PairRole::Drop) => {}
        }
    }
    output
}

fn push_edge_replacement<'t>(
    output: &mut Vec<Element<'t>>,
    role: &Option<PairRole<'t>>,
    expansion: Expansion,
    shell: &FormatShell<'t>,
    open_edge: bool,
) {
    match role {
        Some(PairRole::FormatOpen(kind)) => {
            output.push(Element::Partial(PartialElement::InlineFormatOpen(*kind)));
        }
        Some(PairRole::FormatClose(kind)) => {
            output.push(Element::Partial(PartialElement::InlineFormatClose(*kind)));
        }
        Some(PairRole::ColorOpen(color, background)) => {
            output.push(Element::Partial(PartialElement::InlineColorOpen(
                Box::new(color.clone()),
                *background,
            )));
        }
        Some(PairRole::ColorClose) => {
            output.push(Element::Partial(PartialElement::InlineColorClose));
        }
        Some(PairRole::Drop) => {}
        Some(PairRole::LiteralMarker(kind)) => {
            output.push(Element::Text(Cow::Borrowed(kind.open_marker())));
        }
        Some(PairRole::LiteralText(text)) => {
            output.push(Element::Text(Cow::Borrowed(text)));
        }
        None => match expansion {
            Expansion::Format(kind) => {
                output.push(Element::Partial(if open_edge {
                    PartialElement::InlineFormatOpen(kind)
                } else {
                    PartialElement::InlineFormatClose(kind)
                }));
            }
            Expansion::Color => {
                if let FormatShell::Color { color, background } = shell {
                    if open_edge {
                        output.push(Element::Partial(PartialElement::InlineColorOpen(
                            Box::new(color.clone()),
                            *background,
                        )));
                    } else {
                        output.push(Element::Partial(PartialElement::InlineColorClose));
                    }
                }
            }
        },
    }
}

fn expansion_of(element: &Element<'_>) -> Option<Expansion> {
    if let Element::Container(container) = element
        && container.attributes().get().is_empty()
        && !subtree_has_barrier(element)
    {
        match kind_from_container(container.ctype()) {
            Some(InlineFormatKind::Bold) => {
                return Some(Expansion::Format(InlineFormatKind::Bold));
            }
            Some(InlineFormatKind::Italics) => {
                return Some(Expansion::Format(InlineFormatKind::Italics));
            }
            Some(InlineFormatKind::Underline) => {
                return Some(Expansion::Format(InlineFormatKind::Underline));
            }
            _ => {}
        }
    }
    let marker_texts: &[&str] = match element {
        Element::Container(container)
            if container.ctype() == ContainerType::Monospace =>
        {
            &MONO_EXPANSION_MARKER_TEXTS
        }
        _ => &MARKER_TEXTS,
    };
    if !subtree_has_marker_text(element, marker_texts) {
        return None;
    }
    match element {
        Element::Color { .. } => Some(Expansion::Color),
        Element::Container(container) => {
            if !container.attributes().get().is_empty() {
                return None;
            }
            Some(Expansion::Format(kind_from_container(container.ctype())?))
        }
        _ => None,
    }
}

fn subtree_has_marker_text(element: &Element<'_>, marker_texts: &[&str]) -> bool {
    match element {
        Element::Text(value) => marker_texts.contains(&value.as_ref()),
        _ => formatter_children(element).is_some_and(|children| {
            children
                .iter()
                .any(|child| subtree_has_marker_text(child, marker_texts))
        }),
    }
}

fn subtree_has_barrier(element: &Element<'_>) -> bool {
    if pairing_barrier(element) {
        return true;
    }
    formatter_children(element)
        .is_some_and(|children| children.iter().any(subtree_has_barrier))
}

fn pairing_barrier(element: &Element<'_>) -> bool {
    match element {
        Element::Container(container) => kind_from_container(container.ctype()).is_none(),
        Element::Anchor { .. }
        | Element::Code(_)
        | Element::Collapsible { .. }
        | Element::Table(_)
        | Element::TabView(_)
        | Element::List { .. }
        | Element::DefinitionList(_)
        | Element::Include { .. }
        | Element::Math { .. }
        | Element::HorizontalRule
        | Element::TableOfContents { .. }
        | Element::FootnoteBlock { .. } => true,
        Element::Module(module) => !module.is_inline_host_fragment(),
        Element::Partial(partial) => matches!(
            partial,
            PartialElement::ListItem(_)
                | PartialElement::TableRow(_)
                | PartialElement::TableCell(_)
                | PartialElement::Tab(_)
                | PartialElement::WikidotBlockOpen(
                    WikidotBlockShell::Div { .. }
                        | WikidotBlockShell::Note { .. }
                        | WikidotBlockShell::Collapsible { .. }
                )
                | PartialElement::WikidotBlockClose(
                    WikidotBlockCloseKind::Div { .. }
                        | WikidotBlockCloseKind::Note { .. }
                        | WikidotBlockCloseKind::Collapsible { .. }
                )
        ),
        _ => false,
    }
}

fn proj_starts_with_pad(item: &ProjItem<'_>) -> bool {
    matches!(item, ProjItem::Text(value) if value.starts_with(' ') || value.starts_with('\t'))
}

fn proj_ends_with_pad(item: &ProjItem<'_>) -> bool {
    matches!(item, ProjItem::LineLeadingSpace)
        || matches!(item, ProjItem::Text(value) if value.ends_with(' ') || value.ends_with('\t'))
}

fn projection_has_content(items: &[ProjItem<'_>]) -> bool {
    items.iter().any(|item| match item {
        ProjItem::Text(value) => !value.trim().is_empty(),
        ProjItem::Content
        | ProjItem::LineBreak
        | ProjItem::LinkContent
        | ProjItem::ScopeClose => true,
        ProjItem::PartialLike
        | ProjItem::LineLeadingSpace
        | ProjItem::Barrier
        | ProjItem::EdgeOpen(_)
        | ProjItem::EdgeClose(_)
        | ProjItem::FormatEventOpen(_)
        | ProjItem::FormatEventClose(_)
        | ProjItem::ColorEventOpen
        | ProjItem::ColorEventClose
        | ProjItem::ColorEdgeOpen
        | ProjItem::ColorEdgeClose => false,
    })
}

/// Where the segment group's boundaries sit in the marker projection.
///
/// A marker pair whose opener and closer sit in different segments is a
/// pair that crosses an explicit-list item boundary (live substitutes the
/// block before inline pairing). Live consumes an EMPTY such pair: both
/// markers vanish and nothing is styled (`a __` / `__b`), unlike the
/// same-item empty body which stays literal. `padded_starts` marks the first
/// real content of a segment whose source whitespace cannot be seen by the
/// projection: a closer there is padded on live and cannot close a symmetric
/// format pair.
#[derive(Clone, Copy, Default)]
struct PairSegmentCtx<'a> {
    starts: &'a [usize],
    padded_starts: &'a [usize],
}

impl PairSegmentCtx<'_> {
    fn crosses_segment(&self, index: usize) -> bool {
        self.starts.binary_search(&index).is_ok()
    }

    fn padded_at(&self, index: usize) -> bool {
        self.padded_starts.binary_search(&index).is_ok()
    }
}

#[derive(Clone, Copy, Default)]
struct PairScopes<'a> {
    flags: Option<&'a [ProjFlags]>,
    segments: PairSegmentCtx<'a>,
}

fn pair_symmetric_markers<'t>(
    projection: &[ProjItem<'_>],
    roles: &mut [Option<PairRole<'t>>],
    kind: InlineFormatKind,
    edges_required: bool,
    mut pairs: Option<&mut Vec<(usize, usize, InlineFormatKind)>>,
    foster_start: Option<usize>,
    scopes: PairScopes<'_>,
) -> bool {
    // A marker pair may only cross items of the SAME native list (live
    // treats each native list as its own pairing chunk; markers outside
    // a native list never pair with markers inside it). A pair whose
    // closer is in the fostered tail is exempt from the scope rule: the
    // caller's splice-context filter governs those pairs.
    let is_foster_cross = |open_index: usize, index: usize| -> bool {
        foster_start.is_some_and(|start| open_index < start && index >= start)
    };
    let same_scope = |open_index: usize, index: usize| -> bool {
        scopes
            .flags
            .is_none_or(|flags| flags[open_index].list_scope == flags[index].list_scope)
    };
    let marker = kind.open_marker();
    let mut siblings: Vec<Option<usize>> = vec![None; projection.len()];
    let mut edge_stack: Vec<usize> = Vec::new();
    for (index, item) in projection.iter().enumerate() {
        match item {
            ProjItem::EdgeOpen(edge_kind) if *edge_kind == kind => {
                edge_stack.push(index);
            }
            ProjItem::EdgeClose(edge_kind) if *edge_kind == kind => {
                if let Some(open_index) = edge_stack.pop() {
                    siblings[open_index] = Some(index);
                    siblings[index] = Some(open_index);
                }
            }
            _ => {}
        }
    }
    let mut edge_active = vec![false; projection.len()];
    let mut segment_start = 0;
    let mut segment_has_literal = false;
    for index in 0..=projection.len() {
        if index == projection.len() || matches!(projection[index], ProjItem::Barrier) {
            if segment_has_literal {
                edge_active[segment_start..index].fill(true);
            }
            segment_start = index + 1;
            segment_has_literal = false;
        } else if matches!(projection[index], ProjItem::Text(value) if value == marker) {
            segment_has_literal = true;
        }
    }
    let is_candidate = |index: usize| -> bool {
        match projection[index] {
            ProjItem::Text(value) => value == marker,
            ProjItem::EdgeOpen(edge_kind) | ProjItem::EdgeClose(edge_kind) => {
                edge_kind == kind && edge_active[index]
            }
            _ => false,
        }
    };
    let mut found = false;
    let mut open: Option<usize> = None;
    let mut depth = 0usize;
    for (index, item) in projection.iter().enumerate() {
        if matches!(item, ProjItem::Barrier) {
            open = None;
            continue;
        }
        match item {
            ProjItem::FormatEventOpen(event_kind) if *event_kind == kind => {
                depth += 1;
                continue;
            }
            ProjItem::FormatEventClose(event_kind) if *event_kind == kind => {
                depth = depth.saturating_sub(1);
                continue;
            }
            _ => {}
        }
        if depth > 0 || !is_candidate(index) {
            continue;
        }
        match open {
            None => {
                if projection
                    .get(index + 1)
                    .is_some_and(|next| !proj_starts_with_pad(next))
                {
                    open = Some(index);
                }
            }
            Some(open_index) => {
                // A container whose body is only scope-open partials (a
                // span or anchor opening with no content of its own) is a
                // settled pair: live pairs the two markers around the
                // scope opening and the empty pair dissolves, so the
                // opener must not stay pending and steal a later marker
                // as its close.
                if siblings[open_index] == Some(index)
                    && matches!(projection[open_index], ProjItem::EdgeOpen(_))
                    && foster_start.is_none_or(|start| open_index >= start)
                    && roles[open_index].is_none()
                    && roles[index].is_none()
                    && projection[open_index + 1..index]
                        .iter()
                        .all(|item| matches!(item, ProjItem::PartialLike))
                {
                    open = None;
                    continue;
                }
                if !same_scope(open_index, index) && !is_foster_cross(open_index, index) {
                    open = None;
                    continue;
                }
                let pairs_edges = matches!(
                    projection[open_index],
                    ProjItem::EdgeOpen(_) | ProjItem::EdgeClose(_)
                ) || matches!(
                    projection[index],
                    ProjItem::EdgeOpen(_) | ProjItem::EdgeClose(_)
                );

                // On the foster path a raw `--` closer in the fostered
                // tail still pairs with a raw `--` opener in the cells
                // (live pairs across the splice before dash conversion
                // claims the `--`); the caller's splice-context filter
                // then keeps or reverts the pair. Tail-internal pairs
                // stay with the sequence-level strike recovery.
                let raw_foster_pair = foster_start.is_some_and(|start| {
                    open_index < start
                        && index >= start
                        && matches!(projection[open_index], ProjItem::Text(_))
                        && matches!(projection[index], ProjItem::Text(_))
                });
                if edges_required && !pairs_edges && !raw_foster_pair {
                    open = Some(index);
                    continue;
                }
                let has_content =
                    projection_has_content(&projection[open_index + 1..index]);
                let literal_pair = matches!(projection[open_index], ProjItem::Text(_))
                    && matches!(projection[index], ProjItem::Text(_));
                let padded_newline_repair = literal_pair
                    && matches!(
                        kind,
                        InlineFormatKind::Bold
                            | InlineFormatKind::Italics
                            | InlineFormatKind::Underline
                            | InlineFormatKind::Superscript
                            | InlineFormatKind::Subscript
                    )
                    && match &projection[open_index + 1..index] {
                        [ProjItem::LineBreak] => true,
                        [ProjItem::LineBreak, ProjItem::Text(value)] => {
                            !value.trim().is_empty()
                        }
                        _ => false,
                    };
                if index == open_index + 1
                    && literal_pair
                    && scopes.segments.crosses_segment(index)
                {
                    // Live consumes an empty pair that crosses an item
                    // boundary: both markers vanish and nothing is styled
                    // (`a __` / `__b`), unlike a same-item empty body which
                    // stays literal.
                    if roles[open_index].is_none() && roles[index].is_none() {
                        roles[open_index] = Some(PairRole::Drop);
                        roles[index] = Some(PairRole::Drop);
                        found = true;
                    }
                    open = None;
                    continue;
                }
                if !padded_newline_repair
                    && !proj_ends_with_pad(&projection[index - 1])
                    && !scopes.segments.padded_at(index)
                    && has_content
                {
                    if siblings[open_index] != Some(index)
                        && roles[open_index].is_none()
                        && roles[index].is_none()
                    {
                        roles[open_index] = Some(PairRole::FormatOpen(kind));
                        roles[index] = Some(PairRole::FormatClose(kind));
                        if let Some(pairs) = &mut pairs {
                            pairs.push((open_index, index, kind));
                        }
                        for endpoint in [open_index, index] {
                            if let Some(sibling) = siblings[endpoint]
                                && roles[sibling].is_none()
                            {
                                roles[sibling] = Some(PairRole::LiteralMarker(kind));
                            }
                        }
                        for swept in open_index..=index {
                            let is_edge = matches!(
                                projection[swept],
                                ProjItem::EdgeOpen(edge_kind)
                                    | ProjItem::EdgeClose(edge_kind)
                                if edge_kind == kind
                            );
                            if is_edge && roles[swept].is_none() {
                                roles[swept] = Some(PairRole::LiteralMarker(kind));
                                if let Some(sibling) = siblings[swept]
                                    && roles[sibling].is_none()
                                {
                                    roles[sibling] = Some(PairRole::LiteralMarker(kind));
                                }
                            }
                        }
                        found = true;
                    }
                    open = None;
                } else if literal_pair
                    && !has_content
                    && roles[open_index].is_none()
                    && roles[index].is_none()
                    && projection[open_index + 1..index].iter().any(|item| {
                        matches!(item, ProjItem::PartialLike | ProjItem::ScopeClose)
                    })
                {
                    roles[open_index] = Some(PairRole::Drop);
                    roles[index] = Some(PairRole::Drop);
                    found = true;
                    open = None;
                }
            }
        }
    }
    found
}

fn pair_monospace_markers<'t>(
    projection: &[ProjItem<'_>],
    roles: &mut [Option<PairRole<'t>>],
    mut pairs: Option<&mut Vec<(usize, usize, InlineFormatKind)>>,
    scopes: Option<&[ProjFlags]>,
    foster_start: Option<usize>,
    segments: PairSegmentCtx<'_>,
) -> bool {
    let mut found = false;
    let mut open: Option<usize> = None;
    let mut depth = 0usize;
    for (index, item) in projection.iter().enumerate() {
        if matches!(item, ProjItem::Barrier) {
            open = None;
            continue;
        }
        match item {
            ProjItem::FormatEventOpen(InlineFormatKind::Monospace) => {
                depth += 1;
                continue;
            }
            ProjItem::FormatEventClose(InlineFormatKind::Monospace) => {
                depth = depth.saturating_sub(1);
                continue;
            }
            _ => {}
        }
        if depth > 0 {
            continue;
        }
        match open {
            None => {
                if matches!(item, ProjItem::Text(value) if *value == "{{") {
                    open = Some(index);
                }
            }
            Some(open_index) => {
                if scopes.is_some_and(|flags| {
                    flags[open_index].list_scope != flags[index].list_scope
                }) && !foster_start
                    .is_some_and(|start| open_index < start && index >= start)
                {
                    open = None;
                    continue;
                }
                let has_content =
                    projection_has_content(&projection[open_index + 1..index]);
                let closer = matches!(item, ProjItem::Text(value) if *value == "}}");
                if closer
                    && index == open_index + 1
                    && segments.crosses_segment(index)
                    && matches!(projection[open_index], ProjItem::Text(_))
                {
                    // Empty pair crossing an item boundary: live consumes
                    // both markers ("a {{" / "}}b" renders nothing).
                    if roles[open_index].is_none() && roles[index].is_none() {
                        roles[open_index] = Some(PairRole::Drop);
                        roles[index] = Some(PairRole::Drop);
                        found = true;
                    }
                    open = None;
                    continue;
                }
                if closer && has_content {
                    if projection[open_index + 1..index]
                        .iter()
                        .any(|item| matches!(item, ProjItem::LinkContent))
                    {
                        open = None;
                        continue;
                    }
                    if roles[open_index].is_none() && roles[index].is_none() {
                        roles[open_index] =
                            Some(PairRole::FormatOpen(InlineFormatKind::Monospace));
                        roles[index] =
                            Some(PairRole::FormatClose(InlineFormatKind::Monospace));
                        if let Some(pairs) = &mut pairs {
                            pairs.push((open_index, index, InlineFormatKind::Monospace));
                        }
                        found = true;
                    }
                    open = None;
                }
            }
        }
    }
    found
}

enum ColorHead<'t> {
    Literal(Cow<'t, str>, bool),
    Container(usize),
}

fn pair_color_markers<'t>(
    projection: &[ProjItem<'_>],
    roles: &mut [Option<PairRole<'t>>],
    segments: PairSegmentCtx<'_>,
) -> bool {
    let mut color_edges: Vec<Option<usize>> = vec![None; projection.len()];
    let mut stack: Vec<usize> = Vec::new();
    for (index, item) in projection.iter().enumerate() {
        match item {
            ProjItem::ColorEdgeOpen => stack.push(index),
            ProjItem::ColorEdgeClose => {
                if let Some(open) = stack.pop() {
                    color_edges[open] = Some(index);
                    color_edges[index] = Some(open);
                }
            }
            _ => {}
        }
    }

    let mut found = false;
    let mut pending: Option<(usize, usize, ColorHead<'t>)> = None;
    let mut event_depth = 0usize;
    let mut edge_depth = 0usize;
    for index in 0..projection.len() {
        if matches!(projection[index], ProjItem::Barrier) {
            pending = None;
            continue;
        }
        if pending.is_none() {
            if event_depth == 0
                && edge_depth == 0
                && let Some(ColorHeadMatch {
                    color,
                    background,
                    len,
                }) = color_head_at(projection, index)
            {
                pending =
                    Some((index, index + len, ColorHead::Literal(color, background)));
            } else if event_depth == 0
                && edge_depth == 0
                && matches!(projection[index], ProjItem::ColorEdgeOpen)
            {
                pending = Some((index, index + 1, ColorHead::Container(index)));
            }
        } else if event_depth == 0 {
            let (head, content_start, head_kind) =
                pending.as_ref().expect("checked above");
            let (head, content_start) = (*head, *content_start);
            let inside_edge = matches!(head_kind, ColorHead::Container(_));
            let at_candidate_depth = if inside_edge {
                edge_depth == 1
            } else {
                edge_depth == 0
            };
            let has_content = index >= content_start
                && projection_has_content(&projection[content_start..index]);
            let text_marker =
                matches!(projection[index], ProjItem::Text(value) if value == "##");
            if at_candidate_depth && has_content && text_marker {
                let head_kind = pending.take().expect("checked above").2;
                if roles[head].is_none() && roles[index].is_none() {
                    match head_kind {
                        ColorHead::Literal(color, background) => {
                            roles[head] = Some(PairRole::ColorOpen(color, background));
                            for slot in &mut roles[head + 1..content_start] {
                                *slot = Some(PairRole::Drop);
                            }
                            roles[index] = Some(PairRole::ColorClose);
                            found = true;
                        }
                        ColorHead::Container(open) => {
                            roles[index] = Some(PairRole::ColorClose);
                            if let Some(close) = color_edges[open]
                                && roles[close].is_none()
                            {
                                roles[close] = Some(PairRole::LiteralText("##"));
                            }
                            found = true;
                        }
                    }
                }
            } else if at_candidate_depth
                && text_marker
                && index == content_start
                && matches!(head_kind, ColorHead::Literal(..))
                && segments.crosses_segment(index)
            {
                // Empty color pair crossing an item boundary: live consumes
                // both markers and renders nothing (unlike the same-item
                // empty body, which stays literal).
                pending = None;
                if roles[head].is_none() && roles[index].is_none() {
                    for slot in &mut roles[head..=index] {
                        *slot = Some(PairRole::Drop);
                    }
                    found = true;
                }
            } else if matches!(head_kind, ColorHead::Container(_))
                && matches!(projection[index], ProjItem::ColorEdgeClose)
                && color_edges[head] == Some(index)
            {
                pending = None;
            }
        }
        match projection[index] {
            ProjItem::ColorEventOpen => event_depth += 1,
            ProjItem::ColorEventClose => event_depth = event_depth.saturating_sub(1),
            ProjItem::ColorEdgeOpen => edge_depth += 1,
            ProjItem::ColorEdgeClose => edge_depth = edge_depth.saturating_sub(1),
            _ => {}
        }
    }
    found
}

struct ColorHeadMatch<'t> {
    color: Cow<'t, str>,
    background: bool,
    len: usize,
}

fn color_head_at<'t>(
    projection: &[ProjItem<'_>],
    start: usize,
) -> Option<ColorHeadMatch<'t>> {
    if !matches!(projection.get(start), Some(ProjItem::Text(value)) if *value == "##") {
        return None;
    }
    let mut color = String::new();
    for (offset, item) in projection[start + 1..].iter().enumerate() {
        let ProjItem::Text(value) = item else {
            return None;
        };
        if *value == "|" {
            let color = normalize_wikidot_color(&color)?.into_owned();
            return Some(ColorHeadMatch {
                color: Cow::Owned(color),
                background: false,
                len: offset + 2,
            });
        }
        color.push_str(value);
    }
    None
}

fn repair_dash_runs_pass<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    truncate_dash_run_containers(elements) | pair_dash_run_stream(elements)
}

fn repair_crossed_dash_shell_boundary_pass<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    fn boundary_shell(element: &Element<'_>) -> bool {
        matches!(
            FormatShell::from_element(element),
            Some(FormatShell::Container { kind, .. })
                if kind != InlineFormatKind::Strikethrough
        )
    }

    let mut changed = false;
    let mut index = 0;
    while index + 1 < elements.len() {
        let crosses =
            boundary_shell(&elements[index]) && boundary_shell(&elements[index + 1]);
        if !crosses {
            index += 1;
            continue;
        }

        let second = elements.remove(index + 1);
        let first = elements.remove(index);
        let (first_shell, mut first_children) =
            FormatShell::into_parts(first).expect("boundary first has a shell");
        let (mut second_shell, mut second_children) =
            FormatShell::into_parts(second).expect("boundary second has a shell");
        if !strip_cross_boundary_dash_open(&mut first_children)
            || !strip_cross_boundary_dash_close(&mut second_children)
        {
            elements.insert(index, second_shell.build(second_children));
            elements.insert(index, first_shell.build(first_children));
            index += 1;
            continue;
        }

        let strike = strike_shell_with_retained_control();
        first_children.push(strike.build(Vec::new()));
        if second_children.is_empty()
            && let FormatShell::Container { attributes, .. } = &mut second_shell
        {
            attributes.insert("data-ftml-retain-control-format", Cow::Borrowed(""));
        }

        elements.insert(index, second_shell.build(second_children));
        elements.insert(index, first_shell.build(first_children));
        changed = true;
        index += 1;
    }
    changed
}

fn strip_cross_boundary_dash_open(elements: &mut Vec<Element<'_>>) -> bool {
    let Some((Element::Text(value), prefix)) = elements.split_last() else {
        return false;
    };
    if !value.ends_with("--") || value.ends_with("---") {
        return false;
    }
    let mut before = String::new();
    for element in prefix {
        let Element::Text(value) = element else {
            return false;
        };
        before.push_str(value);
    }
    before.push_str(value.strip_suffix("--").expect("checked dash suffix"));
    if before.contains("---") || before.matches("--").count() % 2 == 1 {
        return false;
    }
    strip_trailing_dash_marker(elements)
}

fn strip_cross_boundary_dash_close(elements: &mut Vec<Element<'_>>) -> bool {
    let Some(Element::Text(value)) = elements.first() else {
        return false;
    };
    if !value.starts_with("--") || value.starts_with("---") {
        return false;
    }
    strip_leading_dash_marker(elements)
}

fn strip_trailing_dash_marker(elements: &mut Vec<Element<'_>>) -> bool {
    let Some(Element::Text(value)) = elements.last_mut() else {
        return false;
    };
    let Some(rest) = value.strip_suffix("--") else {
        return false;
    };
    let rest = rest.to_owned();
    if rest.is_empty() {
        elements.pop();
    } else {
        *value = Cow::Owned(rest);
    }
    true
}

fn strip_leading_dash_marker(elements: &mut Vec<Element<'_>>) -> bool {
    let Some(Element::Text(value)) = elements.first_mut() else {
        return false;
    };
    let Some(rest) = value.strip_prefix("--") else {
        return false;
    };
    let rest = rest.to_owned();
    if rest.is_empty() {
        elements.remove(0);
    } else {
        *value = Cow::Owned(rest);
    }
    true
}

const DASH_ATOM_CHAR: char = '\u{1}';

#[derive(Clone, Copy, PartialEq, Eq)]
enum DashUnit {
    Text,
    Atom(char),
    Partial,
    Barrier,
}

fn dash_unit(element: &Element<'_>, admit_link: bool) -> DashUnit {
    match element {
        Element::Text(value) if *value == FORCED_BREAK_SPACE => DashUnit::Barrier,
        Element::Text(value) if value.as_ref() == "\u{2}" => {
            DashUnit::Atom(DASH_SEGMENT_GUARD)
        }
        Element::Text(value)
            if value.chars().any(crate::parsing::is_discarded_control) =>
        {
            DashUnit::Barrier
        }
        Element::Text(_) => DashUnit::Text,
        Element::LineBreak => DashUnit::Atom('\n'),
        Element::Partial(partial) => match partial {
            PartialElement::WikidotEmptyInlineOwner
            | PartialElement::WikidotEmptyRawSpan
            | PartialElement::InlineSizeOpen(..)
            | PartialElement::InlineSizeClose(_)
            | PartialElement::InlineSpanOpen(..)
            | PartialElement::InlineSpanClose(_)
            | PartialElement::InlineFormatOpen(_)
            | PartialElement::InlineFormatClose(_)
            | PartialElement::InlineColorOpen(..)
            | PartialElement::InlineColorClose
            | PartialElement::InlineAnchorOpen(..)
            | PartialElement::InlineAnchorClose(_) => DashUnit::Partial,
            _ => DashUnit::Barrier,
        },
        Element::Link { .. } if admit_link => DashUnit::Atom(DASH_ATOM_CHAR),
        Element::Raw(_) => DashUnit::Atom(DASH_ATOM_CHAR),
        _ => {
            let Some(shell) = FormatShell::from_element(element) else {
                return DashUnit::Barrier;
            };
            if shell.kind() == FormatKind::Strike
                || subtree_has_dash_pair(element)
                || (matches!(
                    shell.kind(),
                    FormatKind::Monospace
                        | FormatKind::Bold
                        | FormatKind::Italics
                        | FormatKind::Underline
                ) && subtree_has_plain_strike(element))
            {
                DashUnit::Barrier
            } else {
                DashUnit::Atom(DASH_ATOM_CHAR)
            }
        }
    }
}

fn subtree_has_dash_pair(element: &Element<'_>) -> bool {
    match element {
        Element::Text(value) => value.contains("--"),
        Element::Container(container) => {
            container.elements().iter().any(subtree_has_dash_pair)
        }
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            elements.iter().any(subtree_has_dash_pair)
        }
        Element::Link { label, .. } => matches!(
            label.as_ref(),
            LinkLabel::Text(value) | LinkLabel::Slug(value) if value.contains("--")
        ),
        _ => false,
    }
}

fn subtree_has_plain_strike(element: &Element<'_>) -> bool {
    if is_plain_strike(element) {
        return true;
    }
    formatter_children(element)
        .is_some_and(|children| children.iter().any(subtree_has_plain_strike))
}

enum DashScanUnit {
    Text {
        element: usize,
        start: usize,
        end: usize,
    },
    Atom {
        element: usize,
        pos: usize,
    },
    Partial {
        element: usize,
        pos: usize,
    },
}

struct DashScan {
    stream: Vec<char>,
    char_offsets: Vec<usize>,
    units: Vec<DashScanUnit>,
    end: usize,
}

fn build_dash_scan<'t>(
    get: &dyn Fn(usize) -> Option<&'t Element<'t>>,
    count: usize,
    start: usize,
    admit_link: bool,
) -> DashScan {
    let mut scan = DashScan {
        stream: Vec::new(),
        char_offsets: Vec::new(),
        units: Vec::new(),
        end: start,
    };
    let mut index = start;
    while index < count {
        let Some(element) = get(index) else {
            break;
        };
        match dash_unit(element, admit_link) {
            DashUnit::Text => {
                let value = text(element).expect("text unit holds text");
                let start_pos = scan.stream.len();
                for (offset, ch) in value.char_indices() {
                    scan.stream.push(ch);
                    scan.char_offsets.push(offset);
                }
                scan.units.push(DashScanUnit::Text {
                    element: index,
                    start: start_pos,
                    end: scan.stream.len(),
                });
                if value.ends_with("--")
                    && get(index + 1).is_some_and(|next| {
                        matches!(
                            next,
                            Element::Partial(PartialElement::InlineSpanClose(_))
                        )
                    })
                {
                    scan.stream.push(DASH_SEGMENT_GUARD);
                    scan.char_offsets.push(0);
                }
            }
            DashUnit::Atom(ch) => {
                scan.units.push(DashScanUnit::Atom {
                    element: index,
                    pos: scan.stream.len(),
                });
                scan.stream.push(ch);
                scan.char_offsets.push(0);
            }
            DashUnit::Partial => {
                scan.units.push(DashScanUnit::Partial {
                    element: index,
                    pos: scan.stream.len(),
                });
            }
            DashUnit::Barrier => break,
        }
        index += 1;
    }
    scan.end = index;
    scan
}

/// A line break adjacent to `--` counts as content for the strike
/// edge rules: live pairs a `--` opener followed by a line break (the
/// break renders `<br />` inside the span) and a closer preceded by
/// one. A space or tab still disqualifies the edge.
fn dash_stream_edge_adjacent(ch: char) -> bool {
    ch != DASH_SEGMENT_GUARD && (!ch.is_whitespace() || ch == '\n')
}

fn dash_stream_close(stream: &[char], content_start: usize) -> Option<usize> {
    let mut index = content_start + 1;
    while index + 1 < stream.len() {
        if stream[index] == '-'
            && stream[index + 1] == '-'
            && dash_stream_edge_adjacent(stream[index - 1])
        {
            return Some(index);
        }
        index += 1;
    }
    None
}

fn dash_stream_opener(stream: &[char], from: usize) -> Option<usize> {
    (from..stream.len().saturating_sub(2)).find(|&pos| {
        stream[pos] == '-'
            && stream[pos + 1] == '-'
            && dash_stream_edge_adjacent(stream[pos + 2])
    })
}

fn dash_stream_pairs(stream: &[char]) -> Vec<(usize, usize)> {
    let mut pairs = Vec::new();
    let mut index = 0;
    while index + 4 < stream.len() {
        let Some(open) = dash_stream_opener(stream, index) else {
            break;
        };
        let Some(close) = dash_stream_close(stream, open + 2) else {
            break;
        };
        pairs.push((open, close));
        index = close + 2;
    }
    pairs
}

fn dash_stream_has_unmatched_opener(stream: &[char], pairs: &[(usize, usize)]) -> bool {
    let from = pairs.last().map(|&(_, close)| close + 2).unwrap_or(0);
    let Some(open) = dash_stream_opener(stream, from) else {
        return false;
    };
    dash_stream_close(stream, open + 2).is_none()
}

fn emit_dash_segments<'t>(
    input: &mut [Option<Element<'t>>],
    scan: &DashScan,
    char_segment: &dyn Fn(usize) -> Option<usize>,
    partial_segment: &dyn Fn(usize) -> usize,
    content: &[bool],
    segments: &mut [Vec<Element<'t>>],
) {
    for unit in &scan.units {
        match *unit {
            DashScanUnit::Text {
                element,
                start,
                end,
            } => {
                let value = text(input[element].as_ref().expect("unit element present"))
                    .expect("text unit holds text")
                    .to_owned();
                let mut pos = start;
                while pos < end {
                    let owner = char_segment(pos);
                    let mut next = pos + 1;
                    while next < end && char_segment(next) == owner {
                        next += 1;
                    }
                    if let Some(segment) = owner {
                        let byte_start = scan.char_offsets[pos];
                        let byte_end = if next < end {
                            scan.char_offsets[next]
                        } else {
                            value.len()
                        };
                        if pos == start && next == end && !content[segment] {
                            segments[segment].push(take_element(input, element));
                        } else {
                            push_dash_split_text(
                                &mut segments[segment],
                                &value[byte_start..byte_end],
                            );
                        }
                    }
                    pos = next;
                }
            }
            DashScanUnit::Atom { element, pos } => {
                let segment = char_segment(pos).expect("atom lands outside markers");
                segments[segment].push(take_element(input, element));
            }
            DashScanUnit::Partial { element, pos } => {
                let segment = partial_segment(pos);
                segments[segment].push(take_element(input, element));
            }
        }
    }
}

fn truncate_dash_run_containers<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    if !elements.iter().any(|element| {
        matches!(
            element,
            Element::Container(container)
                if container.ctype() == ContainerType::Strikethrough
        )
    }) {
        return false;
    }
    let mut input = take_elements(elements);
    let mut output = Vec::with_capacity(input.len());
    let mut changed = false;
    let mut index = 0;

    while index < input.len() {
        let is_strike = matches!(
            input[index].as_ref(),
            Some(Element::Container(container))
                if container.ctype() == ContainerType::Strikethrough
        );
        if !is_strike {
            output.push(take_element(&mut input, index));
            index += 1;
            continue;
        }
        let (mut replacement, truncated) =
            truncate_strike_visible(take_element(&mut input, index));
        if truncated {
            output.append(&mut replacement);
            changed = true;
            index += 1;
            continue;
        }
        input[index] = Some(
            replacement
                .pop()
                .expect("untruncated strike returns its element"),
        );
        if let Some((replacement, next)) = truncate_strike_deep(&mut input, index) {
            output.extend(replacement);
            changed = true;
            index = next;
            continue;
        }
        output.push(take_element(&mut input, index));
        index += 1;
    }

    *elements = output;
    changed
}

fn truncate_strike_visible<'t>(element: Element<'t>) -> (Vec<Element<'t>>, bool) {
    let (shell, children) =
        FormatShell::into_parts(element).expect("strike container has a shell");
    let mut input: Vec<Option<Element<'t>>> = children.into_iter().map(Some).collect();
    let scan = build_dash_scan(
        &|index| input.get(index).and_then(|element| element.as_ref()),
        input.len(),
        0,
        true,
    );
    let close = if scan.stream.first().is_some_and(|ch| !ch.is_whitespace()) {
        dash_stream_close(&scan.stream, 0)
    } else {
        None
    };
    let Some(close) = close else {
        return (
            vec![
                shell.build(
                    input
                        .into_iter()
                        .map(|element| element.expect("child present"))
                        .collect(),
                ),
            ],
            false,
        );
    };
    let mut segments = vec![Vec::new(), Vec::new()];
    emit_dash_segments(
        &mut input,
        &scan,
        &|pos| {
            if pos < close {
                Some(0)
            } else if pos < close + 2 {
                None
            } else {
                Some(1)
            }
        },
        &|pos| usize::from(pos >= close),
        &[true, false],
        &mut segments,
    );
    let mut segments = segments.into_iter();
    let content = segments.next().expect("content segment");
    let mut tail = segments.next().expect("tail segment");
    for element in input.into_iter().skip(scan.end) {
        tail.push(element.expect("child present"));
    }
    let mut replacement = vec![shell.build(content)];
    replacement.append(&mut tail);
    replacement.push(Element::Text(FormatKind::Strike.close_marker().into()));
    (replacement, true)
}

#[derive(Default)]
struct DeepStream {
    stream: Vec<char>,
    seams: Vec<usize>,
    markers: Vec<usize>,
    expanded: bool,
}

fn dash_deep_shell<'t>(element: &Element<'t>) -> Option<FormatShell<'t>> {
    if let Element::Container(container) = element
        && !container.attributes().get().is_empty()
    {
        return None;
    }
    let shell = FormatShell::from_element(element)?;
    if shell.kind() == FormatKind::Strike || subtree_has_barrier(element) {
        return None;
    }
    Some(shell)
}

fn is_plain_strike(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Container(container)
            if container.ctype() == ContainerType::Strikethrough
                && container.attributes().get().is_empty()
    )
}

fn is_inline_span_close(element: Option<&Element<'_>>) -> bool {
    matches!(
        element,
        Some(Element::Partial(PartialElement::InlineSpanClose(_)))
    )
}

fn dash_deep_subtree(element: &Element<'_>) -> Option<DeepStream> {
    let children = formatter_children(element)?;
    let mut out = DeepStream::default();
    if is_plain_strike(element) {
        out.stream.extend(['-', '-']);
        if is_inline_span_close(children.first()) {
            out.stream.push(DASH_SEGMENT_GUARD);
        }
        dash_deep_seq(children, true, &mut out)?;
        out.stream.extend(['-', '-']);
    } else {
        dash_deep_seq(children, true, &mut out)?;
    }
    Some(out)
}

fn dash_deep_seq(
    elements: &[Element<'_>],
    inside: bool,
    out: &mut DeepStream,
) -> Option<usize> {
    let mut consumed = 0;
    for (index, element) in elements.iter().enumerate() {
        let next_is_span_close = is_inline_span_close(elements.get(index + 1));
        let shell = dash_deep_shell(element);
        let strike = inside && is_plain_strike(element);
        if shell.is_some() || strike {
            let sub = dash_deep_subtree(element);
            if let Some(sub) = sub
                && (strike || sub.stream.windows(2).any(|pair| pair == ['-', '-']))
            {
                let base = out.stream.len();
                out.stream.extend(sub.stream.iter());
                if strike && next_is_span_close {
                    out.stream.push(DASH_SEGMENT_GUARD);
                }
                out.seams.extend(sub.seams.iter().map(|pos| pos + base));
                out.markers.extend(sub.markers.iter().map(|pos| pos + base));
                if shell.is_some() {
                    if base > 0 {
                        out.seams.push(base - 1);
                    }
                    out.seams.push(base + sub.stream.len() - 1);
                    if sub.stream.first() == Some(&'-') && sub.stream.get(1) == Some(&'-')
                    {
                        out.markers.push(base);
                    }
                }
                out.expanded = true;
                consumed += 1;
                continue;
            }
        }
        match dash_unit(element, true) {
            DashUnit::Text => {
                let value = text(element).expect("text unit holds text");
                out.stream.extend(value.chars());
                if value.ends_with("--") && next_is_span_close {
                    out.stream.push(DASH_SEGMENT_GUARD);
                }
                consumed += 1;
            }
            DashUnit::Atom(ch) => {
                out.stream.push(ch);
                consumed += 1;
            }
            DashUnit::Partial => {
                consumed += 1;
            }
            DashUnit::Barrier => {
                if inside {
                    return None;
                }
                break;
            }
        }
    }
    Some(consumed)
}

fn dash_deep_apply<'t>(
    elements: Vec<Element<'t>>,
    inside: bool,
    flat: &mut Vec<Option<Element<'t>>>,
) {
    for element in elements {
        let shell = dash_deep_shell(&element);
        let strike = inside && is_plain_strike(&element);
        if shell.is_some() || strike {
            let sub = dash_deep_subtree(&element);
            if let Some(sub) = sub
                && (strike || sub.stream.windows(2).any(|pair| pair == ['-', '-']))
            {
                if strike {
                    flat.push(Some(Element::Text(
                        FormatKind::Strike.close_marker().into(),
                    )));
                    let (_, children) = FormatShell::into_parts(element)
                        .expect("strike container has parts");
                    dash_deep_apply(children, true, flat);
                    flat.push(Some(Element::Text(
                        FormatKind::Strike.close_marker().into(),
                    )));
                } else {
                    let shell = shell.expect("shell present");
                    flat.push(Some(dash_flatten_edge(&shell, true)));
                    let (_, children) = FormatShell::into_parts(element)
                        .expect("flatten shell has parts");
                    dash_deep_apply(children, true, flat);
                    flat.push(Some(dash_flatten_edge(&shell, false)));
                }
                continue;
            }
        }
        flat.push(Some(element));
    }
}

fn dash_deep_close(
    stream: &[char],
    content_start: usize,
    seams: &[usize],
    markers: &[usize],
) -> Option<usize> {
    let mut index = content_start + 1;
    while index + 1 < stream.len() {
        if stream[index] == '-'
            && stream[index + 1] == '-'
            && (markers.contains(&index)
                || (!seams.contains(&index)
                    && stream[index - 1] != DASH_SEGMENT_GUARD
                    && !stream[index - 1].is_whitespace()))
        {
            return Some(index);
        }
        index += 1;
    }
    None
}

fn dash_deep_opener(stream: &[char], from: usize, seams: &[usize]) -> Option<usize> {
    (from..stream.len().saturating_sub(2)).find(|&pos| {
        !seams.contains(&pos)
            && stream[pos] == '-'
            && stream[pos + 1] == '-'
            && stream[pos + 2] != DASH_SEGMENT_GUARD
            && !stream[pos + 2].is_whitespace()
    })
}

fn dash_deep_pairs(
    stream: &[char],
    seams: &[usize],
    markers: &[usize],
) -> Vec<(usize, usize)> {
    let mut first = dash_deep_close(stream, 2, seams, markers);
    if markers.contains(&2) && stream[2] == '-' && stream[3] == '-' {
        first = Some(2);
    }
    let Some(first) = first else {
        return Vec::new();
    };
    let mut pairs = vec![(0, first)];
    let mut cursor = first + 2;
    while cursor + 4 < stream.len() {
        let Some(open) = dash_deep_opener(stream, cursor, seams) else {
            break;
        };
        let Some(close) = dash_deep_close(stream, open + 2, seams, markers) else {
            break;
        };
        pairs.push((open, close));
        cursor = close + 2;
    }
    pairs
}

fn truncate_strike_deep<'t>(
    input: &mut [Option<Element<'t>>],
    strike_index: usize,
) -> Option<(Vec<Element<'t>>, usize)> {
    let element = input[strike_index].as_ref()?;
    let Element::Container(container) = element else {
        return None;
    };
    if container.ctype() != ContainerType::Strikethrough {
        return None;
    }
    let children = container.elements();
    let plain_scan =
        build_dash_scan(&|index| children.get(index), children.len(), 0, true);
    if plain_scan
        .stream
        .first()
        .is_some_and(|ch| ch.is_whitespace())
    {
        return None;
    }
    if dash_stream_close(&plain_scan.stream, 0).is_some() {
        return None;
    }
    let mut deep = DeepStream::default();
    let consumed = dash_deep_seq(children, false, &mut deep)?;
    if consumed == 0 || !deep.expanded {
        return None;
    }
    if deep.stream.first().is_some_and(|ch| ch.is_whitespace()) {
        return None;
    }
    let rest_empty = consumed == children.len();
    let mut pair_stream = vec!['-', '-'];
    if is_inline_span_close(children.first()) {
        pair_stream.push(DASH_SEGMENT_GUARD);
    }
    let deep_offset = pair_stream.len();
    pair_stream.extend(deep.stream.iter());
    let mut continuation_end = strike_index + 1;
    if rest_empty {
        pair_stream.extend(['-', '-']);
        if is_inline_span_close(input.get(strike_index + 1).and_then(Option::as_ref)) {
            pair_stream.push(DASH_SEGMENT_GUARD);
        }
        let continuation_scan = build_dash_scan(
            &|index| {
                input
                    .get(strike_index + 1 + index)
                    .and_then(|element| element.as_ref())
            },
            input.len() - strike_index - 1,
            0,
            true,
        );
        pair_stream.extend(continuation_scan.stream.iter());
        continuation_end = strike_index + 1 + continuation_scan.end;
    }
    let seams: Vec<usize> = deep.seams.iter().map(|pos| pos + deep_offset).collect();
    let markers: Vec<usize> = deep.markers.iter().map(|pos| pos + deep_offset).collect();
    let pairs = dash_deep_pairs(&pair_stream, &seams, &markers);
    if !matches!(pairs.first(), Some(&(0, _))) {
        return None;
    }
    let mut flat: Vec<Option<Element<'t>>> = Vec::new();
    flat.push(Some(Element::Text(
        FormatKind::Strike.close_marker().into(),
    )));
    let strike = take_element(input, strike_index);
    let (_, strike_children) =
        FormatShell::into_parts(strike).expect("strike container has parts");
    let mut child_iter = strike_children.into_iter();
    let head: Vec<Element<'t>> = child_iter.by_ref().take(consumed).collect();
    let rest_children: Vec<Element<'t>> = child_iter.collect();
    dash_deep_apply(head, false, &mut flat);
    if rest_empty {
        flat.push(Some(Element::Text(
            FormatKind::Strike.close_marker().into(),
        )));
        for element_index in strike_index + 1..continuation_end {
            flat.push(Some(take_element(input, element_index)));
        }
    } else {
        for child in rest_children {
            flat.push(Some(child));
        }
        flat.push(Some(Element::Text(
            FormatKind::Strike.close_marker().into(),
        )));
    }
    let flat_scan = build_dash_scan(
        &|index| flat.get(index).and_then(|element| element.as_ref()),
        flat.len(),
        0,
        true,
    );
    debug_assert_eq!(flat_scan.stream, pair_stream);
    let mut output = Vec::new();
    emit_dash_pairs_flat(&mut flat, &flat_scan, &pairs, &mut output);
    let close_index = output
        .iter()
        .position(|element| {
            matches!(
                element,
                Element::Partial(PartialElement::InlineFormatClose(
                    InlineFormatKind::Strikethrough,
                ))
            )
        })
        .unwrap_or(0);
    for element in &mut output[..close_index] {
        if is_exact_text(element, "--") {
            *element = Element::Text(Cow::Borrowed("\u{2014}"));
        }
    }
    for element in flat.into_iter().skip(flat_scan.end) {
        output.push(element.expect("unscanned element present"));
    }
    let next = if rest_empty {
        continuation_end
    } else {
        strike_index + 1
    };
    Some((output, next))
}

fn emit_dash_pairs<'t>(
    input: &mut [Option<Element<'t>>],
    scan: &DashScan,
    pairs: &[(usize, usize)],
    output: &mut Vec<Element<'t>>,
) {
    let mut segments: Vec<Vec<Element<'t>>> =
        (0..pairs.len() * 2 + 1).map(|_| Vec::new()).collect();
    let content: Vec<bool> = (0..pairs.len() * 2 + 1)
        .map(|segment| segment % 2 == 1)
        .collect();
    let mut owners: Vec<Option<usize>> = vec![None; scan.stream.len()];
    let mut cursor = 0;
    for (pair, &(open, close)) in pairs.iter().enumerate() {
        for owner in &mut owners[cursor..open] {
            *owner = Some(pair * 2);
        }
        for owner in &mut owners[open + 2..close] {
            *owner = Some(pair * 2 + 1);
        }
        cursor = close + 2;
    }
    for owner in &mut owners[cursor..] {
        *owner = Some(pairs.len() * 2);
    }
    emit_dash_segments(
        input,
        scan,
        &|pos| owners[pos],
        &|pos| {
            for (pair, &(open, close)) in pairs.iter().enumerate() {
                if pos <= open {
                    return pair * 2;
                }
                if pos < close {
                    return pair * 2 + 1;
                }
            }
            pairs.len() * 2
        },
        &content,
        &mut segments,
    );
    for (segment_index, segment) in segments.into_iter().enumerate() {
        if segment_index % 2 == 1 {
            if !segment.is_empty() {
                output.push(strike_shell().build(segment));
            }
        } else {
            output.extend(segment);
        }
    }
}

fn pair_dash_run_stream<'t>(elements: &mut Vec<Element<'t>>) -> bool {
    if !elements.iter().any(|element| {
        dash_run_len(element).is_some()
            || matches!(
                element,
                Element::Text(value) if value.as_bytes().windows(2).any(|w| w == b"--")
            )
    }) {
        return false;
    }
    let mut input = take_elements(elements);
    let mut output = Vec::with_capacity(input.len());
    let mut changed = false;
    let mut index = 0;

    while index < input.len() {
        let scan = build_dash_scan(
            &|element_index| {
                input
                    .get(element_index)
                    .and_then(|element| element.as_ref())
            },
            input.len(),
            index,
            false,
        );
        if scan.end < input.len()
            && let Some(next) =
                expand_dash_format_container(&mut input, index, &scan, &mut output)
        {
            changed = true;
            index = next;
            continue;
        }
        if scan.end == index {
            output.push(take_element(&mut input, index));
            index += 1;
            continue;
        }
        let has_newline_only_pair = scan
            .stream
            .windows(5)
            .any(|window| window == ['-', '-', '\n', '-', '-']);
        if !has_newline_only_pair
            && !scan
                .stream
                .windows(3)
                .any(|window| window == ['-', '-', '-'])
        {
            for element_index in index..scan.end {
                output.push(take_element(&mut input, element_index));
            }
            index = scan.end;
            continue;
        }
        let pairs = dash_stream_pairs(&scan.stream);
        if dash_stream_has_unmatched_opener(&scan.stream, &pairs)
            && let Some(next) =
                expand_dash_strike_container(&mut input, index, &scan, &mut output)
        {
            changed = true;
            index = next;
            continue;
        }
        if pairs.is_empty() {
            for element_index in index..scan.end {
                output.push(take_element(&mut input, element_index));
            }
            index = scan.end;
            continue;
        }
        changed = true;
        emit_dash_pairs(&mut input, &scan, &pairs, &mut output);
        index = scan.end;
    }

    *elements = output;
    changed
}

fn expand_dash_strike_container<'t>(
    input: &mut Vec<Option<Element<'t>>>,
    start: usize,
    scan: &DashScan,
    output: &mut Vec<Element<'t>>,
) -> Option<usize> {
    let container_index = scan.end;
    let container = input.get(container_index).and_then(Option::as_ref)?;
    let Element::Container(container_ref) = container else {
        return None;
    };
    if container_ref.ctype() != ContainerType::Strikethrough {
        return None;
    }
    let children = container_ref.elements();
    let child_scan =
        build_dash_scan(&|index| children.get(index), children.len(), 0, false);
    if child_scan.end != children.len() {
        return None;
    }
    let continuation = build_dash_scan(
        &|element_index| {
            input
                .get(element_index)
                .and_then(|element| element.as_ref())
        },
        input.len(),
        container_index + 1,
        false,
    );
    let mut stream = scan.stream.clone();
    stream.extend(['-', '-']);
    if matches!(
        children.first(),
        Some(Element::Partial(PartialElement::InlineSpanClose(_)))
    ) {
        stream.push(DASH_SEGMENT_GUARD);
    }
    stream.extend(child_scan.stream.iter());
    stream.extend(['-', '-']);
    if matches!(
        input.get(container_index + 1).and_then(Option::as_ref),
        Some(Element::Partial(PartialElement::InlineSpanClose(_)))
    ) {
        stream.push(DASH_SEGMENT_GUARD);
    }
    stream.extend(continuation.stream.iter());
    let pairs = dash_stream_pairs(&stream);
    let boundary = scan.stream.len();
    if !pairs
        .iter()
        .any(|&(open, close)| open < boundary && close >= boundary)
    {
        return None;
    }
    let mut flat: Vec<Option<Element<'t>>> = Vec::new();
    for element_index in start..scan.end {
        flat.push(Some(take_element(input, element_index)));
    }
    flat.push(Some(Element::Text(
        FormatKind::Strike.close_marker().into(),
    )));
    let container_element = take_element(input, container_index);
    let (_, children) =
        FormatShell::into_parts(container_element).expect("strike container has parts");
    for child in children {
        flat.push(Some(child));
    }
    flat.push(Some(Element::Text(
        FormatKind::Strike.close_marker().into(),
    )));
    for element_index in container_index + 1..continuation.end {
        flat.push(Some(take_element(input, element_index)));
    }
    let flat_scan = build_dash_scan(
        &|element_index| flat.get(element_index).and_then(|element| element.as_ref()),
        flat.len(),
        0,
        false,
    );
    debug_assert_eq!(flat_scan.stream, stream);
    emit_dash_pairs(&mut flat, &flat_scan, &pairs, output);
    Some(continuation.end)
}

fn dash_flatten_shell<'t>(element: &Element<'t>) -> Option<FormatShell<'t>> {
    dash_flatten_shell_parts(element).map(|(shell, _)| shell)
}

fn dash_flatten_shell_parts<'a, 't>(
    element: &'a Element<'t>,
) -> Option<(FormatShell<'t>, &'a [Element<'t>])> {
    let (shell, children) = match element {
        Element::Container(container) => {
            if !container.attributes().get().is_empty() {
                return None;
            }
            (FormatShell::from_element(element)?, container.elements())
        }
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            (FormatShell::from_element(element)?, elements.as_slice())
        }
        _ => return None,
    };
    if shell.kind() == FormatKind::Strike {
        return None;
    }
    // Triage2 (live D2, r6-r11): Bold, Italics, and Underline shells behave
    // like Monospace when their body is a sole nested strikethrough.
    // `--a **--b--**` pairs the outer dashes across the shell (the shell
    // then splits, preserving the inner dash as em-dash); `--a __--b--__`
    // extends the outer pair to the underline close (lowering already
    // extends strike-close inside Underline, and splits inside Bold/Italics,
    // per the crossed-underline-close-inside and strike-close-inside-bold
    // pins).
    let has_dash_material = subtree_has_dash_pair(element)
        || (matches!(
            shell.kind(),
            FormatKind::Monospace
                | FormatKind::Bold
                | FormatKind::Italics
                | FormatKind::Underline
        ) && subtree_has_plain_strike(element));
    if !has_dash_material || subtree_has_barrier(element) {
        return None;
    }
    Some((shell, children))
}

fn dash_flatten_edge<'t>(shell: &FormatShell<'t>, open: bool) -> Element<'t> {
    match shell {
        FormatShell::Container { kind, .. } => {
            let kind = *kind;
            Element::Partial(if open {
                PartialElement::InlineFormatOpen(kind)
            } else {
                PartialElement::InlineFormatClose(kind)
            })
        }
        FormatShell::Color { color, background } => {
            if open {
                Element::Partial(PartialElement::InlineColorOpen(
                    Box::new(color.clone()),
                    *background,
                ))
            } else {
                Element::Partial(PartialElement::InlineColorClose)
            }
        }
    }
}

fn dash_flatten_scan(children: &[Element<'_>]) -> Option<Vec<char>> {
    let mut stream = Vec::new();
    for (index, child) in children.iter().enumerate() {
        let next_is_span_close = matches!(
            children.get(index + 1),
            Some(Element::Partial(PartialElement::InlineSpanClose(_)))
        );
        if is_plain_strike(child) {
            let inner = formatter_children(child)?;
            stream.extend(['-', '-']);
            if matches!(
                inner.first(),
                Some(Element::Partial(PartialElement::InlineSpanClose(_)))
            ) {
                stream.push(DASH_SEGMENT_GUARD);
            }
            stream.extend(dash_flatten_scan(inner)?);
            stream.extend(['-', '-']);
            if next_is_span_close {
                stream.push(DASH_SEGMENT_GUARD);
            }
            continue;
        }
        if dash_flatten_shell(child).is_some() {
            let inner = formatter_children(child)?;
            stream.extend(dash_flatten_scan(inner)?);
            continue;
        }
        match dash_unit(child, false) {
            DashUnit::Text => {
                let value = text(child).expect("text unit holds text");
                let ends_with_dashes = value.ends_with("--");
                stream.extend(value.chars());
                if ends_with_dashes && next_is_span_close {
                    stream.push(DASH_SEGMENT_GUARD);
                }
            }
            DashUnit::Atom(ch) => stream.push(ch),
            DashUnit::Partial => {}
            DashUnit::Barrier => return None,
        }
    }
    Some(stream)
}

fn dash_flatten_apply<'t>(
    children: Vec<Element<'t>>,
    flat: &mut Vec<Option<Element<'t>>>,
) {
    for child in children {
        if is_plain_strike(&child) {
            flat.push(Some(Element::Text(
                FormatKind::Strike.close_marker().into(),
            )));
            let (_, grandchildren) =
                FormatShell::into_parts(child).expect("strike container has parts");
            dash_flatten_apply(grandchildren, flat);
            flat.push(Some(Element::Text(
                FormatKind::Strike.close_marker().into(),
            )));
            continue;
        }
        if let Some(shell) = dash_flatten_shell(&child) {
            flat.push(Some(dash_flatten_edge(&shell, true)));
            let (_, grandchildren) =
                FormatShell::into_parts(child).expect("flatten shell has parts");
            dash_flatten_apply(grandchildren, flat);
            flat.push(Some(dash_flatten_edge(&shell, false)));
            continue;
        }
        flat.push(Some(child));
    }
}

fn expand_dash_format_container<'t>(
    input: &mut Vec<Option<Element<'t>>>,
    start: usize,
    scan: &DashScan,
    output: &mut Vec<Element<'t>>,
) -> Option<usize> {
    let container_index = scan.end;
    let container = input.get(container_index).and_then(Option::as_ref)?;
    let (shell, children) = dash_flatten_shell_parts(container)?;
    let child_stream = dash_flatten_scan(children)?;
    let continuation = build_dash_scan(
        &|element_index| {
            input
                .get(element_index)
                .and_then(|element| element.as_ref())
        },
        input.len(),
        container_index + 1,
        false,
    );
    let mut stream = scan.stream.clone();
    stream.extend(child_stream.iter());
    stream.extend(continuation.stream.iter());
    let open_edge = scan.stream.len();
    let close_edge = open_edge + child_stream.len();
    let mut pair_stream = stream.clone();
    if open_edge > 0 && pair_stream[open_edge - 1].is_whitespace() {
        pair_stream[open_edge - 1] = '\u{1}';
    }
    let pairs = dash_stream_pairs(&pair_stream);
    if !pairs.iter().any(|&(open, close)| {
        (open < open_edge && close >= open_edge)
            || (open < close_edge && close >= close_edge)
    }) {
        return None;
    }
    let open_partial = dash_flatten_edge(&shell, true);
    let close_partial = dash_flatten_edge(&shell, false);
    let mut flat: Vec<Option<Element<'t>>> = Vec::new();
    for element_index in start..scan.end {
        flat.push(Some(take_element(input, element_index)));
    }
    flat.push(Some(open_partial));
    let container_element = take_element(input, container_index);
    let (_, children) =
        FormatShell::into_parts(container_element).expect("flatten shell has parts");
    dash_flatten_apply(children, &mut flat);
    flat.push(Some(close_partial));
    for element_index in container_index + 1..continuation.end {
        flat.push(Some(take_element(input, element_index)));
    }
    let flat_scan = build_dash_scan(
        &|element_index| flat.get(element_index).and_then(|element| element.as_ref()),
        flat.len(),
        0,
        false,
    );
    debug_assert_eq!(flat_scan.stream, stream);
    emit_dash_pairs_flat(&mut flat, &flat_scan, &pairs, output);
    Some(continuation.end)
}

fn strike_event<'t>(open: bool) -> Element<'t> {
    Element::Partial(if open {
        PartialElement::InlineFormatOpen(InlineFormatKind::Strikethrough)
    } else {
        PartialElement::InlineFormatClose(InlineFormatKind::Strikethrough)
    })
}

fn push_dash_text_piece<'t>(
    output: &mut Vec<Element<'t>>,
    scan: &DashScan,
    value: &str,
    run_start: usize,
    run_end: usize,
    unit_end: usize,
) {
    let byte_start = scan.char_offsets[run_start];
    let byte_end = if run_end < unit_end {
        scan.char_offsets[run_end]
    } else {
        value.len()
    };
    push_dash_split_text(output, &value[byte_start..byte_end]);
}

fn emit_dash_pairs_flat<'t>(
    input: &mut [Option<Element<'t>>],
    scan: &DashScan,
    pairs: &[(usize, usize)],
    output: &mut Vec<Element<'t>>,
) {
    let mut dropped = vec![false; scan.stream.len()];
    let mut events: Vec<(usize, bool)> = Vec::with_capacity(pairs.len() * 2);
    for &(open, close) in pairs {
        dropped[open] = true;
        dropped[open + 1] = true;
        dropped[close] = true;
        dropped[close + 1] = true;
        events.push((open, true));
        events.push((close, false));
    }
    let mut next_event = 0;
    for unit in &scan.units {
        match *unit {
            DashScanUnit::Text {
                element,
                start,
                end,
            } => {
                while next_event < events.len() && events[next_event].0 <= start {
                    output.push(strike_event(events[next_event].1));
                    next_event += 1;
                }
                if !(start..end).any(|pos| dropped[pos]) {
                    output.push(take_element(input, element));
                    continue;
                }
                let value = text(input[element].as_ref().expect("unit element present"))
                    .expect("text unit holds text")
                    .to_owned();
                let mut run_start: Option<usize> = None;
                for (offset, &is_dropped) in dropped[start..end].iter().enumerate() {
                    let pos = start + offset;
                    if is_dropped {
                        if let Some(run) = run_start.take() {
                            push_dash_text_piece(output, scan, &value, run, pos, end);
                        }
                        if next_event < events.len() && events[next_event].0 == pos {
                            output.push(strike_event(events[next_event].1));
                            next_event += 1;
                        }
                        continue;
                    }
                    if run_start.is_none() {
                        run_start = Some(pos);
                    }
                }
                if let Some(run) = run_start {
                    push_dash_text_piece(output, scan, &value, run, end, end);
                }
            }
            DashScanUnit::Atom { element, .. } => {
                output.push(take_element(input, element));
            }
            DashScanUnit::Partial { element, pos } => {
                output.push(take_element(input, element));
                while next_event < events.len() && events[next_event].0 == pos {
                    output.push(strike_event(events[next_event].1));
                    next_event += 1;
                }
            }
        }
    }
    if next_event < events.len() {
        unreachable!();
    }
}

fn outer_candidates<'t>(elements: &[Element<'t>]) -> Vec<Option<OuterCandidate<'t>>> {
    (0..elements.len())
        .map(|index| outer_candidate(elements, index))
        .collect()
}

fn next_candidate_indices(
    candidates: &[Option<OuterCandidate<'_>>],
) -> Vec<Option<usize>> {
    let mut result = vec![None; candidates.len()];
    let mut next = None;
    for index in (0..candidates.len()).rev() {
        result[index] = next;
        if candidates[index].is_some() {
            next = Some(index);
        }
    }
    result
}

fn next_any_formatter_indices(elements: &[Element<'_>]) -> Vec<Option<usize>> {
    let mut result = vec![None; elements.len()];
    let mut next = None;
    for index in (0..elements.len()).rev() {
        result[index] = next;
        if FormatShell::from_element(&elements[index]).is_some() {
            next = Some(index);
        }
    }
    result
}

fn next_formatter_indices(
    elements: &[Element<'_>],
) -> Vec<[Option<usize>; FORMAT_KIND_COUNT]> {
    let mut result = vec![[None; FORMAT_KIND_COUNT]; elements.len()];
    let mut next = [None; FORMAT_KIND_COUNT];
    for index in (0..elements.len()).rev() {
        result[index] = next;
        if let Some(shell) = FormatShell::from_element(&elements[index]) {
            next[shell.kind().index()] = Some(index);
        }
    }
    result
}

fn next_crossed_indices(
    elements: &[Element<'_>],
) -> Vec<[Option<CrossTarget>; FORMAT_KIND_COUNT]> {
    let mut result = vec![[None; FORMAT_KIND_COUNT]; elements.len()];
    let mut next = [None; FORMAT_KIND_COUNT];
    for index in (0..elements.len()).rev() {
        result[index] = next;
        let Some((inner_shell, children)) =
            FormatShell::from_element_parts(&elements[index])
        else {
            continue;
        };
        for outer_kind in FormatKind::ALL {
            if outer_kind == inner_shell.kind() {
                continue;
            }
            let close_index = if outer_kind == FormatKind::Strike {
                find_valid_dash_close(children)
            } else {
                find_text_marker(children, outer_kind.close_marker())
            };
            if let Some(marker_index) = close_index {
                next[outer_kind.index()] = Some(CrossTarget {
                    inner_index: index,
                    marker_index,
                });
            }
        }
    }
    result
}

fn next_valid_dash_closes(elements: &[Element<'_>]) -> Vec<Option<usize>> {
    let mut result = vec![None; elements.len()];
    let mut next = None;
    for index in (0..elements.len()).rev() {
        result[index] = next;
        if matches!(elements[index], Element::FootnoteBlock { .. }) {
            next = None;
            continue;
        }
        let valid_close = dash_run_len(&elements[index])
            .is_some_and(|length| length >= 2)
            && !dash_marker_occupies_its_line(elements, index)
            && index
                .checked_sub(1)
                .and_then(|previous| elements.get(previous))
                .is_none_or(|element| !element_ends_with_ascii_space(element));
        if valid_close {
            next = Some(index);
        }
    }
    result
}

fn take_elements<'t>(elements: &mut Vec<Element<'t>>) -> Vec<Option<Element<'t>>> {
    mem::take(elements).into_iter().map(Some).collect()
}

fn take_element<'t>(elements: &mut [Option<Element<'t>>], index: usize) -> Element<'t> {
    elements[index]
        .take()
        .expect("normalization ranges do not overlap")
}

fn take_range<'t>(
    elements: &mut [Option<Element<'t>>],
    range: Range<usize>,
) -> Vec<Element<'t>> {
    range.filter_map(|index| elements[index].take()).collect()
}

fn discard_range(elements: &mut [Option<Element<'_>>], range: Range<usize>) {
    for index in range {
        elements[index].take();
    }
}

pub(crate) fn lower_wikidot_root_dash_runs(elements: &mut Vec<Element<'_>>) {
    unwrap_wikidot_bare_color_ol_lead_paragraphs(elements);
    if !elements
        .iter()
        .any(|element| dash_run_len(element).is_some())
    {
        return;
    }
    let mut output = Vec::with_capacity(elements.len());
    for element in elements.drain(..) {
        match dash_run_len(&element) {
            Some(run_len) => output.extend(wikidot_dash_run_elements(run_len)),
            None => output.push(element),
        }
    }
    *elements = output;
}

fn unwrap_wikidot_bare_color_ol_lead_paragraphs(elements: &mut Vec<Element<'_>>) {
    let mut unwrap_paragraphs = Vec::new();
    for index in 0..elements.len() {
        let Element::List { attributes, .. } = &mut elements[index] else {
            continue;
        };
        if attributes
            .remove(WIKIDOT_LIST_BARE_COLOR_LEAD_EOF_MARKER)
            .is_none()
            || index == 0
        {
            continue;
        }
        let Element::Container(paragraph) = &mut elements[index - 1] else {
            continue;
        };
        if paragraph.ctype() != ContainerType::Paragraph
            || !paragraph.attributes().get().is_empty()
        {
            continue;
        }
        unwrap_paragraphs.push((index - 1, mem::take(paragraph.elements_mut())));
    }
    for (index, inner) in unwrap_paragraphs.into_iter().rev() {
        elements.remove(index);
        elements.splice(index..index, inner);
    }
}

fn lower_dash_runs(elements: &mut Vec<Element<'_>>) {
    if !elements.iter().any(|element| {
        dash_run_len(element).is_some()
            || matches!(element, Element::Text(value) if value.as_bytes().windows(2).any(|w| w == b"--"))
    }) {
        return;
    }
    let mut output = Vec::with_capacity(elements.len());
    for element in elements.drain(..) {
        if let Some(run_len) = dash_run_len(&element) {
            output.extend(wikidot_dash_run_elements(run_len));
            continue;
        }
        let Element::Text(value) = &element else {
            output.push(element);
            continue;
        };
        let invisible_tail = has_shed_body_with_invisible_tail(value);
        let dash_shed = is_script_shed_text(value);
        if (!dash_shed && !invisible_tail) || !value.contains("--") {
            output.push(element);
            continue;
        }
        for piece in dash_split_pieces(value) {
            if piece.len() >= 2
                && piece.bytes().all(|byte| byte == b'-')
                && (!invisible_tail || piece.len() <= 4)
            {
                output.extend(wikidot_dash_run_elements(piece.len()));
            } else {
                output.push(Element::Text(Cow::Owned(piece)));
            }
        }
    }
    *elements = output;
}

pub(crate) fn wikidot_dash_run_elements<'t>(run_len: usize) -> Vec<Element<'t>> {
    debug_assert!(run_len >= 2);
    if run_len == 2 {
        return vec![Element::Text(Cow::Borrowed("\u{2014}"))];
    }

    let mut elements = Vec::with_capacity(run_len / 2);
    for _ in 0..run_len / 5 {
        elements.push(strike_shell().build(vec![Element::Text(Cow::Borrowed("-"))]));
    }
    let remainder = run_len % 5;
    for _ in 0..remainder / 2 {
        elements.push(Element::Text(Cow::Borrowed("\u{2014}")));
    }
    if remainder % 2 == 1 {
        elements.push(Element::Text(Cow::Borrowed("-")));
    }
    elements
}

fn dash_marker_occupies_its_line(elements: &[Element<'_>], index: usize) -> bool {
    elements.get(index).and_then(text) == Some("--")
        && line_edge_beside_marker(elements, index, true)
        && line_edge_beside_marker(elements, index, false)
}

fn dash_marker_occupies_its_line_at(
    elements: &[Option<Element<'_>>],
    index: usize,
) -> bool {
    elements.get(index).and_then(Option::as_ref).and_then(text) == Some("--")
        && option_line_edge(elements, index, true)
        && option_line_edge(elements, index, false)
}

fn option_line_edge(
    elements: &[Option<Element<'_>>],
    index: usize,
    before: bool,
) -> bool {
    let mut cursor = index;
    loop {
        if before {
            if cursor == 0 {
                return true;
            }
            cursor -= 1;
        } else {
            cursor += 1;
            if cursor >= elements.len() {
                return true;
            }
        }
        let Some(element) = elements[cursor].as_ref() else {
            continue;
        };
        match element {
            Element::LineBreak | Element::LineBreaks(_) => return true,
            Element::Text(value) if value.chars().all(char::is_whitespace) => continue,
            _ => return false,
        }
    }
}

fn line_edge_beside_marker(elements: &[Element<'_>], index: usize, before: bool) -> bool {
    let mut cursor = index;
    loop {
        if before {
            if cursor == 0 {
                return true;
            }
            cursor -= 1;
        } else {
            cursor += 1;
            if cursor >= elements.len() {
                return true;
            }
        }
        match &elements[cursor] {
            Element::LineBreak | Element::LineBreaks(_) => return true,
            Element::Text(value) if value.chars().all(char::is_whitespace) => continue,
            _ => return false,
        }
    }
}

fn outer_candidate<'t>(
    elements: &[Element<'t>],
    start: usize,
) -> Option<OuterCandidate<'t>> {
    let marker = text(elements.get(start)?)?;
    if marker == "--" && dash_marker_occupies_its_line(elements, start) {
        return None;
    }
    let simple = match marker {
        "**" => Some((InlineFormatKind::Bold, ContainerType::Bold, "**")),
        "//" => Some((InlineFormatKind::Italics, ContainerType::Italics, "//")),
        "__" => Some((InlineFormatKind::Underline, ContainerType::Underline, "__")),
        "--" => Some((
            InlineFormatKind::Strikethrough,
            ContainerType::Strikethrough,
            "--",
        )),
        ",," => Some((InlineFormatKind::Subscript, ContainerType::Subscript, ",,")),
        "^^" => Some((
            InlineFormatKind::Superscript,
            ContainerType::Superscript,
            "^^",
        )),
        "{{" => Some((InlineFormatKind::Monospace, ContainerType::Monospace, "{{")),
        _ => None,
    };
    if let Some((kind, ctype, literal_marker)) = simple {
        if elements
            .get(start + 1)
            .is_some_and(element_starts_with_ascii_space)
        {
            return None;
        }
        return Some(OuterCandidate {
            shell: FormatShell::Container {
                kind,
                ctype,
                attributes: AttributeMap::new(),
            },
            opener_len: 1,
            literal_marker,
        });
    }

    if marker != "##" {
        return None;
    }
    let mut color = String::new();
    for (offset, element) in elements[start + 1..].iter().enumerate() {
        let value = text(element)?;
        if value == "|" {
            let color = normalize_wikidot_color(&color)?.into_owned().into();
            return Some(OuterCandidate {
                shell: FormatShell::Color {
                    color,
                    background: false,
                },
                opener_len: offset + 2,
                literal_marker: "##",
            });
        }
        color.push_str(value);
    }
    None
}

fn formatter_children<'a, 't>(element: &'a Element<'t>) -> Option<&'a [Element<'t>]> {
    match element {
        Element::Container(container)
            if kind_from_container(container.ctype()).is_some() =>
        {
            Some(container.elements())
        }
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            Some(elements)
        }
        _ => None,
    }
}

fn kind_from_container(ctype: ContainerType) -> Option<InlineFormatKind> {
    match ctype {
        ContainerType::Bold => Some(InlineFormatKind::Bold),
        ContainerType::Italics => Some(InlineFormatKind::Italics),
        ContainerType::Underline => Some(InlineFormatKind::Underline),
        ContainerType::Strikethrough => Some(InlineFormatKind::Strikethrough),
        ContainerType::Subscript => Some(InlineFormatKind::Subscript),
        ContainerType::Superscript => Some(InlineFormatKind::Superscript),
        ContainerType::Monospace => Some(InlineFormatKind::Monospace),
        _ => None,
    }
}

const fn format_kind_from_inline(kind: InlineFormatKind) -> FormatKind {
    match kind {
        InlineFormatKind::Bold => FormatKind::Bold,
        InlineFormatKind::Italics => FormatKind::Italics,
        InlineFormatKind::Underline => FormatKind::Underline,
        InlineFormatKind::Superscript => FormatKind::Superscript,
        InlineFormatKind::Subscript => FormatKind::Subscript,
        InlineFormatKind::Strikethrough => FormatKind::Strike,
        InlineFormatKind::Monospace => FormatKind::Monospace,
    }
}

fn monospace_shell<'t>() -> FormatShell<'t> {
    FormatShell::from_inline_kind(InlineFormatKind::Monospace)
}

fn strike_shell<'t>() -> FormatShell<'t> {
    FormatShell::from_inline_kind(InlineFormatKind::Strikethrough)
}

fn strike_shell_with_retained_control<'t>() -> FormatShell<'t> {
    let mut attributes = AttributeMap::new();
    attributes.insert("data-ftml-retain-control-format", Cow::Borrowed(""));
    FormatShell::Container {
        kind: InlineFormatKind::Strikethrough,
        ctype: ContainerType::Strikethrough,
        attributes,
    }
}

fn find_valid_dash_close(children: &[Element<'_>]) -> Option<usize> {
    children.iter().enumerate().find_map(|(index, element)| {
        if !is_exact_text(element, "--") {
            return None;
        }
        let padded = index > 0 && element_ends_with_pad(&children[index - 1]);
        (!padded).then_some(index)
    })
}

fn element_ends_with_pad(element: &Element<'_>) -> bool {
    matches!(element, Element::Text(value) if value.ends_with(' ') || value.ends_with('\t'))
}

fn find_text_marker(elements: &[Element<'_>], marker: &str) -> Option<usize> {
    elements
        .iter()
        .position(|element| is_exact_text(element, marker))
}

fn take_leading_ascii_space(elements: &mut Vec<Element<'_>>) -> bool {
    let Some(Element::Text(value)) = elements.first_mut() else {
        return false;
    };
    let Some(rest) = value.strip_prefix(' ') else {
        return false;
    };
    if rest.is_empty() {
        elements.remove(0);
    } else {
        *value = Cow::Owned(rest.to_owned());
    }
    true
}

fn dash_run_len(element: &Element<'_>) -> Option<usize> {
    let value = text(element)?;
    (value.len() >= 2 && value.bytes().all(|byte| byte == b'-')).then_some(value.len())
}

fn text<'a, 't>(element: &'a Element<'t>) -> Option<&'a str> {
    match element {
        Element::Text(value) => Some(value),
        _ => None,
    }
}

fn text_cow_mut<'a, 't>(element: &'a mut Element<'t>) -> Option<&'a mut Cow<'t, str>> {
    match element {
        Element::Text(value) => Some(value),
        _ => None,
    }
}

fn is_exact_text(element: &Element<'_>, expected: &str) -> bool {
    text(element) == Some(expected)
}

fn element_starts_with_ascii_space(element: &Element<'_>) -> bool {
    text(element).is_some_and(|value| value.starts_with(' '))
}

fn element_ends_with_ascii_space(element: &Element<'_>) -> bool {
    matches!(
        element,
        Element::Delayed(delayed) if delayed.is_wikidot_line_leading_space()
    ) || text(element).is_some_and(|value| value.ends_with(' '))
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use super::*;
    use crate::tree::{Element, InlineFormatKind, PartialElement};
    use std::borrow::Cow;

    fn text(value: &'static str) -> Element<'static> {
        Element::Text(Cow::Borrowed(value))
    }

    #[test]
    fn inline_repair_screen_flags_each_pass_material() {
        for marker in ["**", "//", "__", "{{", "}}", "##", "--", "^^", ",,"] {
            assert!(
                sequence_has_inline_repair_material(&[text(marker)]),
                "unpadded {marker:?} opens a repair pass",
            );
        }
        assert!(sequence_has_inline_repair_material(&[
            text("plain"),
            text("}}"),
            text("tail"),
        ]));
        assert!(sequence_has_inline_repair_material(&[text("a--b")]));
        assert!(sequence_has_inline_repair_material(&[
            text("a-"),
            text("-b")
        ]));
        assert!(sequence_has_inline_repair_material(&[text("---")]));
        assert!(sequence_has_inline_repair_material(&[Element::LineBreak]));
        assert!(sequence_has_inline_repair_material(&[Element::Partial(
            PartialElement::InlineFormatOpen(InlineFormatKind::Bold),
        )]));
    }

    #[test]
    fn inline_repair_screen_ignores_padded_markers() {
        for marker in ["--", "^^", ",,"] {
            assert!(
                !sequence_has_inline_repair_material(&[
                    text(marker),
                    text(" "),
                    text("x")
                ]),
                "padded {marker:?} is not repair material",
            );
        }
    }

    #[test]
    fn flat_comment_probe_text_skips_repair_passes_without_changes() {
        let mut elements: Vec<Element<'_>> = ["[", "!", "--", " ", "a", " "]
            .into_iter()
            .cycle()
            .take(60)
            .map(text)
            .collect();
        assert!(!sequence_has_inline_repair_material(&elements));
        let original = elements.clone();
        assert!(!normalize_sequence_passes(&mut elements, false));
        assert_eq!(elements, original);
    }

    fn render_wikidot_html(source: &str) -> String {
        use crate::data::PageInfo;
        use crate::layout::Layout;
        use crate::render::{Render, html::HtmlRender};
        use crate::settings::{WikitextMode, WikitextSettings};

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut preprocessed = source.to_owned();
        crate::preprocess_for_layout(&mut preprocessed, settings.layout);
        let tokenization = crate::tokenize(&preprocessed);
        let (tree, _errors) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn wikidot_refcorr54_simple_table_strike_edge_lead_parity() {
        let cases = [
            (
                "s1-space-before-candidate-close",
                "||~ head||\n||--open||\n|| --close-- tail||",
                "<table class=\"wiki-content-table\">\n<tr>\n<th>head</th>\n</tr>\n<tr>\n<td><span style=\"text-decoration: line-through;\">open</span></td>\n</tr>\n<tr>\n<td>&#8212;close tail</td>\n</tr>\n</table>",
            ),
            (
                "s2-unspaced-candidate-close",
                "||~ head||\n||--open||\n||--close-- tail||",
                "<table class=\"wiki-content-table\">\n<tr>\n<th>head</th>\n</tr>\n<tr>\n<td><span style=\"text-decoration: line-through;\">open</span></td>\n</tr>\n<tr>\n<td>close&#8212; tail</td>\n</tr>\n</table>",
            ),
            (
                "s3-local-pair-no-prior-opener",
                "||~ head||\n||local||\n|| --close-- tail||",
                "<table class=\"wiki-content-table\">\n<tr>\n<th>head</th>\n</tr>\n<tr>\n<td>local</td>\n</tr>\n<tr>\n<td><span style=\"text-decoration: line-through;\">close</span> tail</td>\n</tr>\n</table>",
            ),
            (
                "s4-tab-before-candidate-close",
                "||~ head||\n||--open||\n||\t--close-- tail||",
                "<table class=\"wiki-content-table\">\n<tr>\n<th>head</th>\n</tr>\n<tr>\n<td><span style=\"text-decoration: line-through;\">open</span></td>\n</tr>\n<tr>\n<td>&#8212;close tail</td>\n</tr>\n</table>",
            ),
            (
                "s5-fullwidth-before-candidate-close",
                "||~ head||\n||--open||\n||\u{3000}--close-- tail||",
                "<table class=\"wiki-content-table\">\n<tr>\n<th>head</th>\n</tr>\n<tr>\n<td><span style=\"text-decoration: line-through;\">open</span></td>\n</tr>\n<tr>\n<td>\u{3000}close&#8212; tail</td>\n</tr>\n</table>",
            ),
            (
                "s6-two-spaces-before-candidate-close",
                "||~ head||\n||--open||\n||  --close-- tail||",
                "<table class=\"wiki-content-table\">\n<tr>\n<th>head</th>\n</tr>\n<tr>\n<td><span style=\"text-decoration: line-through;\">open</span></td>\n</tr>\n<tr>\n<td>&#8212;close tail</td>\n</tr>\n</table>",
            ),
            (
                "s7-candidate-close-second-cell",
                "||~ head||~ x||\n||--open||x||\n||z|| --close-- tail||",
                "<table class=\"wiki-content-table\">\n<tr>\n<th>head</th>\n<th>x</th>\n</tr>\n<tr>\n<td><span style=\"text-decoration: line-through;\">open</span></td>\n<td>x</td>\n</tr>\n<tr>\n<td>z</td>\n<td>&#8212;close tail</td>\n</tr>\n</table>",
            ),
        ];

        for (name, source, expected) in cases {
            assert_eq!(render_wikidot_html(source), expected, "{name}");
        }
    }

    #[test]
    fn wikidot_refcorr75_strike_empty_raw_at_residue_parity() {
        let cases = [
            (
                "1111-strike-two-lines",
                "@@@@--@@\n @@@@--@@",
                "<p><span style=\"text-decoration: line-through;\">@@<br />\n@@</span></p>",
            ),
            (
                "1111-strike-two-lines-three-at",
                "@@@@--@@@\n @@@@--@@@",
                "<p><span style=\"text-decoration: line-through;\">@@@<br />\n@@@</span></p>",
            ),
            (
                "1111-strike-five-at-control",
                "@@@@@--@@\n @@@@@--@@",
                "<p>@<span style=\"text-decoration: line-through;\">@@<br />\n@</span>@@</p>",
            ),
            (
                "1111-strike-tail-text-stays-outside",
                "--x @@@@--@@y",
                "<p><span style=\"text-decoration: line-through;\">x @@</span>y</p>",
            ),
            ("control-empty-raw-cancel", "@@@@x@@@@", "<p>x</p>"),
            (
                "control-existing-strike-raw",
                "--@@x@@@@--@@--",
                "<p><span style=\"text-decoration: line-through;\"><span style=\"white-space: pre-wrap;\">x</span>@@</span>@@&#8212;</p>",
            ),
            (
                "control-plain-strike-at-residue",
                "--x--@@",
                "<p><span style=\"text-decoration: line-through;\">x</span>@@</p>",
            ),
            (
                "control-bare-empty-owner-not-cancel-owner",
                "--x\n@@@@\n--@@",
                "<p><span style=\"text-decoration: line-through;\">x<br />\n<br /></span> @@</p>",
            ),
        ];

        for (name, source, expected) in cases {
            assert_eq!(render_wikidot_html(source), expected, "{name}");
        }
    }

    #[test]
    fn split_wikidot_inline_marker_text_handles_multibyte_utf8() {
        let pieces = split_wikidot_inline_marker_text("あ**漢**😀");
        assert_eq!(
            pieces,
            vec![
                Element::Text(Cow::Borrowed("あ")),
                Element::Text(Cow::Borrowed("**")),
                Element::Text(Cow::Borrowed("漢")),
                Element::Text(Cow::Borrowed("**")),
                Element::Text(Cow::Borrowed("😀")),
            ]
        );

        let html = render_wikidot_html(
            "Lead((bibcite k))\n[[ul_]]\n[[li]]項目[[/li]]\n[[/ul]]\n[[bibliography]]\n: k : ref\n[[/bibliography]]",
        );
        assert!(html.contains("項目"), "unexpected html: {html}");
    }

    #[test]
    fn wikidot_url_swallowed_closer_triple_dash_and_empty_script_tail() {
        assert_eq!(
            render_wikidot_html(",,https://example.com/p,, __x__"),
            "<p><sub><a href=\"https://example.com/p\">https://example.com/p</a></sub> <span style=\"text-decoration: underline;\">x</span></p>"
        );
        assert_eq!(
            render_wikidot_html("^^https://example.com/p^^ **x**"),
            "<p><sup><a href=\"https://example.com/p\">https://example.com/p</a></sup> <strong>x</strong></p>"
        );
        assert_eq!(
            render_wikidot_html("##red|https://example.com/p## --x--"),
            "<p><span style=\"color: red\"><a href=\"https://example.com/p\">https://example.com/p</a></span> <span style=\"text-decoration: line-through;\">x</span></p>"
        );
        assert_eq!(
            render_wikidot_html("//a --- b --a --- b--//"),
            "<p><em>a <span style=\"text-decoration: line-through;\">- b &#8212;a -</span> b&#8212;</em></p>"
        );
        assert_eq!(
            render_wikidot_html("--a --- b \\\n^^x^^--"),
            "<p><span style=\"text-decoration: line-through;\">a -</span> b <sup>x</sup>&#8212;</p>"
        );
        let sub_empty = render_wikidot_html(
            ",,https://example.com/p,,((bibcite k1)),,,,\n\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]",
        );
        assert!(
            sub_empty.contains(
                "<sub><a href=\"https://example.com/p\">https://example.com/p</a></sub>"
            ) && !sub_empty.contains(",,,,"),
            "empty adjacent subscript tail should elide: {sub_empty}"
        );
        let sub_extra = render_wikidot_html(
            ",,https://example.com/p,,((bibcite k1)),,,,,\n\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]",
        );
        assert!(
            sub_extra.contains(",</p>") && !sub_extra.contains(",,"),
            "fifth comma after empty subscript tail should stay literal: {sub_extra}"
        );
        let sup_empty = render_wikidot_html(
            "^^https://example.com/p^^((bibcite k1))^^^^\n\n[[bibliography]]\n: k1 : Ref\n[[/bibliography]]",
        );
        assert!(
            sup_empty.contains(
                "<sup><a href=\"https://example.com/p\">https://example.com/p</a></sup>"
            ) && !sup_empty.contains("^^^^"),
            "empty adjacent superscript tail should elide: {sup_empty}"
        );
    }

    #[test]
    fn wikidot_url_shed_left_guillemet_and_typography_dash_run() {
        let guillemet = render_wikidot_html(
            "{{[[[page-a | spaced label ]]] https://example.com/u<<}}",
        );
        assert!(
            guillemet.contains("<tt><a") && guillemet.contains("&#171;</tt>"),
            "left guillemet sentinel after URL should allow tt closer: {guillemet}"
        );

        let dash_run = render_wikidot_html("``https://example.com/u...''---");
        assert!(
            dash_run.contains("&#8230;&#8221;&#8212;-</p>"),
            "triple dash after shed ellipsis and quote should normalize: {dash_run}"
        );
    }

    #[test]
    fn wikidot_url_shed_dash_runs_before_non_ascii_lower() {
        for (src, expected) in [
            (
                "https://example.com/u----Ελληνικά",
                "</a>&#8212;&#8212;Ελληνικά</p>",
            ),
            ("https://example.com/u----…", "</a>&#8212;&#8212;…</p>"),
            ("https://example.com/u--日本語", "</a>&#8212;日本語</p>"),
            (
                "https://example.com/u---Кириллица",
                "</a>&#8212;-Кириллица</p>",
            ),
            ("**ftp://example.com/f--🚀", "</a>&#8212;🚀</p>"),
        ] {
            let html = render_wikidot_html(src);
            assert!(html.contains(expected), "{src} -> {html}");
        }
    }

    fn span_close() -> Element<'static> {
        Element::Partial(PartialElement::InlineSpanClose(Box::new(Cow::Borrowed(
            "[[/span]]",
        ))))
    }

    fn strike(children: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Strikethrough,
            children,
            AttributeMap::new(),
        )))
    }

    #[test]
    fn dash_flatten_scan_guards_text_before_span_close() {
        assert_eq!(
            dash_flatten_scan(&[text("--"), span_close()]),
            Some(vec!['-', '-', DASH_SEGMENT_GUARD]),
        );
        assert_eq!(dash_flatten_scan(&[text("--")]), Some(vec!['-', '-']));
        assert_eq!(
            dash_flatten_scan(&[text("a--"), span_close(), text("b")]),
            Some(vec!['a', '-', '-', DASH_SEGMENT_GUARD, 'b']),
        );
        assert_eq!(
            dash_flatten_scan(&[text("--"), text("x")]),
            Some(vec!['-', '-', 'x']),
        );
    }

    #[test]
    fn dash_flatten_scan_guards_strike_markers_before_span_close() {
        assert_eq!(
            dash_flatten_scan(&[strike(vec![text("x")]), span_close()]),
            Some(vec!['-', '-', 'x', '-', '-', DASH_SEGMENT_GUARD]),
        );
        assert_eq!(
            dash_flatten_scan(&[strike(vec![span_close(), text("x")])]),
            Some(vec!['-', '-', DASH_SEGMENT_GUARD, 'x', '-', '-']),
        );
    }

    #[test]
    fn expand_dash_strike_container_guards_marker_edges() {
        let mut input: Vec<Option<Element<'static>>> = vec![
            Some(text("--x")),
            Some(strike(vec![span_close(), text("y")])),
            Some(text("z--")),
        ];
        let scan = build_dash_scan(
            &|index| input.get(index).and_then(Option::as_ref),
            input.len(),
            0,
            false,
        );
        let mut output = Vec::new();
        assert_eq!(
            expand_dash_strike_container(&mut input, 0, &scan, &mut output),
            Some(3),
        );

        let mut input: Vec<Option<Element<'static>>> = vec![
            Some(text("--x")),
            Some(strike(vec![text("y")])),
            Some(span_close()),
            Some(text("z--")),
        ];
        let scan = build_dash_scan(
            &|index| input.get(index).and_then(Option::as_ref),
            input.len(),
            0,
            false,
        );
        let mut output = Vec::new();
        assert_eq!(
            expand_dash_strike_container(&mut input, 0, &scan, &mut output),
            Some(4),
        );
    }

    fn italics(children: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Italics,
            children,
            AttributeMap::new(),
        )))
    }

    #[test]
    fn dash_deep_seq_guards_text_and_strike_before_span_close() {
        let mut deep = DeepStream::default();
        assert_eq!(
            dash_deep_seq(&[text("a--"), span_close(), text("b")], false, &mut deep),
            Some(3),
        );
        assert_eq!(deep.stream, vec!['a', '-', '-', DASH_SEGMENT_GUARD, 'b']);

        let mut deep = DeepStream::default();
        assert_eq!(
            dash_deep_seq(&[strike(vec![span_close(), text("x")])], true, &mut deep),
            Some(1),
        );
        assert_eq!(
            deep.stream,
            vec!['-', '-', DASH_SEGMENT_GUARD, 'x', '-', '-'],
        );

        let mut deep = DeepStream::default();
        assert_eq!(
            dash_deep_seq(&[strike(vec![text("x")]), span_close()], true, &mut deep),
            Some(2),
        );
        assert_eq!(
            deep.stream,
            vec!['-', '-', 'x', '-', '-', DASH_SEGMENT_GUARD],
        );
    }

    #[test]
    fn dash_deep_edges_reject_segment_guard() {
        let stream = ['-', '-', DASH_SEGMENT_GUARD, '-', '-', 'x'];
        assert_eq!(dash_deep_close(&stream, 2, &[], &[]), None);
        assert_eq!(dash_deep_opener(&stream, 0, &[]), Some(3));
    }

    #[test]
    fn truncate_strike_deep_guards_outer_marker_edges() {
        let mut input: Vec<Option<Element<'static>>> = vec![Some(strike(vec![
            span_close(),
            italics(vec![text("--")]),
            text("x"),
        ]))];
        assert!(truncate_strike_deep(&mut input, 0).is_some());

        let mut input: Vec<Option<Element<'static>>> = vec![
            Some(strike(vec![italics(vec![text("--")]), text("x")])),
            Some(span_close()),
            Some(text("y--")),
        ];
        assert!(truncate_strike_deep(&mut input, 0).is_some());
    }
    fn container_element(
        ctype: ContainerType,
        children: Vec<Element<'static>>,
    ) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ctype,
            children,
            AttributeMap::new(),
        )))
    }

    fn color_element(children: Vec<Element<'static>>) -> Element<'static> {
        Element::Color(Box::new(ColorElement {
            color: Cow::Borrowed("red"),
            background: false,
            elements: children,
            attributes: AttributeMap::new(),
        }))
    }

    fn anchor_element(children: Vec<Element<'static>>) -> Element<'static> {
        Element::Anchor {
            target: None,
            attributes: AttributeMap::new(),
            elements: Box::new(children),
        }
    }

    fn list_element(
        items: Vec<ListItem<'static>>,
        wikidot_explicit_block: bool,
    ) -> Element<'static> {
        Element::List {
            ltype: crate::tree::ListType::Bullet,
            items: Box::new(items),
            attributes: AttributeMap::new(),
            wikidot_explicit_block,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }
    }

    fn list_item(children: Vec<Element<'static>>) -> ListItem<'static> {
        ListItem::Elements {
            elements: Box::new(children),
            attributes: AttributeMap::new(),
        }
    }

    fn scored_bridge(children: Vec<Element<'static>>) -> Element<'static> {
        let mut attributes = AttributeMap::new();
        attributes.insert(WIKIDOT_LIST_SCORED_BARE_BRIDGE_MARKER, Cow::Borrowed(""));
        Element::Container(Box::new(Container::new(
            ContainerType::Span,
            children,
            attributes,
        )))
    }

    fn bare_color_lead_list() -> Element<'static> {
        let mut attributes = AttributeMap::new();
        attributes.insert(WIKIDOT_LIST_BARE_COLOR_LEAD_EOF_MARKER, Cow::Borrowed(""));
        Element::List {
            ltype: crate::tree::ListType::Bullet,
            items: Box::new(Vec::new()),
            attributes,
            wikidot_explicit_block: true,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        }
    }

    #[test]
    fn targeted_inline_format_shell_and_walk_helpers() {
        assert!(FormatShell::into_parts(text("plain")).is_err());
        let unsupported_container =
            container_element(ContainerType::Paragraph, vec![text("x")]);
        assert!(matches!(
            FormatShell::into_parts(unsupported_container),
            Err(Element::Container(container)) if container.ctype() == ContainerType::Paragraph
        ));
        assert!(FormatShell::into_parts(color_element(vec![text("x")])).is_ok());
        assert!(is_rendered_frame_block(&container_element(
            ContainerType::Note,
            Vec::new()
        )));
        assert!(!is_rendered_frame_block(&text("x")));

        let mut non_list = text("x");
        assert!(!list_has_tail_lead_space(&mut non_list));
        assert!(split_crossed_paragraph(&text("x")).is_none());
        let paragraph = container_element(
            ContainerType::Paragraph,
            vec![
                Element::Partial(PartialElement::InlineFormatOpen(
                    InlineFormatKind::Bold,
                )),
                Element::LineBreak,
                Element::LineBreak,
                text("tail"),
            ],
        );
        assert!(split_crossed_paragraph(&paragraph).is_none());

        let slots = [
            (InlineFormatKind::Bold, 0),
            (InlineFormatKind::Italics, 1),
            (InlineFormatKind::Underline, 2),
            (InlineFormatKind::Strikethrough, 3),
            (InlineFormatKind::Subscript, 4),
            (InlineFormatKind::Superscript, 5),
            (InlineFormatKind::Monospace, 6),
        ];
        for (kind, slot) in slots {
            assert_eq!(format_kind_slot(kind), slot);
        }

        let mut visits = 0;
        walk_inline_children(
            &anchor_element(vec![color_element(vec![text("x")])]),
            &mut |_| {
                visits += 1;
            },
        );
        assert_eq!(visits, 3);

        let balanced = vec![
            Element::Partial(PartialElement::InlineSpanOpen(
                AttributeMap::new(),
                Box::new(Cow::Borrowed("[[span]]")),
                false,
            )),
            Element::Partial(PartialElement::InlineSpanClose(Box::new(Cow::Borrowed(
                "[[/span]]",
            )))),
            Element::Partial(PartialElement::InlineSizeOpen(Box::new((
                Cow::Borrowed("[[size]]"),
                Cow::Borrowed("120%"),
                None,
            )))),
            Element::Partial(PartialElement::InlineSizeClose(Box::new(Cow::Borrowed(
                "[[/size]]",
            )))),
            Element::Partial(PartialElement::InlineAnchorOpen(AttributeMap::new(), None)),
            Element::Partial(PartialElement::InlineAnchorClose(Box::new(Cow::Borrowed(
                "[[/a]]",
            )))),
            Element::Partial(PartialElement::WikidotEmptyInlineOwner),
        ];
        assert!(segment_partials_balanced(&balanced));
        assert!(!segment_partials_balanced(&[Element::Partial(
            PartialElement::WikidotFoster(Box::new(Vec::new())),
        )]));
        assert!(!segment_partials_balanced(&[list_element(
            Vec::new(),
            false
        )]));
        assert!(!segment_partials_balanced(&[Element::DefinitionList(
            Vec::new()
        )]));
    }

    #[test]
    fn inline_format_scored_bridge_and_paragraph_joins() {
        let bridge = scored_bridge(vec![text("x")]);
        assert!(scored_bare_bridge(&bridge).is_some());
        assert!(scored_bare_bridge(&text("x")).is_none());
        let mut mutable_bridge = scored_bridge(vec![text("x")]);
        assert!(scored_bare_bridge_mut(&mut mutable_bridge).is_some());
        assert!(scored_bare_bridge_mut(&mut text("x")).is_none());

        let mut paragraph_and_list = vec![
            container_element(ContainerType::Paragraph, vec![text("**"), text("x")]),
            list_element(vec![list_item(vec![text("**")])], true),
        ];
        join_paragraph_tail_with_next_explicit_list(&mut paragraph_and_list);
        assert_eq!(paragraph_and_list.len(), 2);

        let mut native_and_bridge = vec![
            list_element(vec![list_item(vec![text("**"), text("x")])], false),
            scored_bridge(vec![text("**"), text("y")]),
            list_element(vec![list_item(vec![text("z")])], false),
        ];
        join_native_list_with_next_scored_explicit_list(&mut native_and_bridge);
        assert!(!native_and_bridge.iter().any(is_scored_bare_bridge));

        let mut empty_bridge = vec![
            list_element(vec![list_item(vec![text("a")])], false),
            scored_bridge(Vec::new()),
            list_element(vec![list_item(vec![text("b")])], false),
        ];
        join_native_list_with_next_scored_explicit_list(&mut empty_bridge);
        assert!(!empty_bridge.iter().any(is_scored_bare_bridge));

        let mut empty_bridge_before_text = vec![
            list_element(vec![list_item(vec![text("a")])], false),
            scored_bridge(Vec::new()),
            text("tail"),
        ];
        join_native_list_with_next_scored_explicit_list(&mut empty_bridge_before_text);
        assert!(!empty_bridge_before_text.iter().any(is_scored_bare_bridge));

        let mut paragraph_and_bridge = vec![
            container_element(ContainerType::Paragraph, vec![text("|| row")]),
            scored_bridge(vec![text("tail")]),
        ];
        join_native_list_with_next_scored_explicit_list(&mut paragraph_and_bridge);
        assert!(matches!(
            paragraph_and_bridge.first(),
            Some(Element::Text(_))
        ));
    }

    #[test]
    fn bare_color_lead_only_unwraps_plain_paragraphs() {
        let mut non_container = vec![text("before"), bare_color_lead_list()];
        unwrap_wikidot_bare_color_ol_lead_paragraphs(&mut non_container);
        assert_eq!(non_container[0], text("before"));
        assert!(matches!(
            &non_container[1],
            Element::List { attributes, .. }
                if !attributes.get().contains_key(WIKIDOT_LIST_BARE_COLOR_LEAD_EOF_MARKER)
        ));

        let mut non_paragraph = vec![
            container_element(ContainerType::Bold, vec![text("before")]),
            bare_color_lead_list(),
        ];
        unwrap_wikidot_bare_color_ol_lead_paragraphs(&mut non_paragraph);
        assert!(matches!(
            &non_paragraph[0],
            Element::Container(container) if container.ctype() == ContainerType::Bold
        ));

        let mut paragraph = vec![
            container_element(ContainerType::Paragraph, vec![text("before")]),
            bare_color_lead_list(),
        ];
        unwrap_wikidot_bare_color_ol_lead_paragraphs(&mut paragraph);
        assert_eq!(paragraph[0], text("before"));
    }

    #[test]
    fn targeted_inline_format_path_and_resumed_helpers() {
        let mut markers = Vec::new();
        let mut punct = Vec::new();
        let elements = vec![
            text(" "),
            text("!"),
            color_element(vec![text("**"), text(" "), text("**")]),
            anchor_element(vec![text("x")]),
        ];
        collect_resumed_paths(&elements, &[], &mut markers, &mut punct);
        assert_eq!(punct.len(), 2);
        assert_eq!(markers.len(), 2);

        let mut elements = vec![
            text("**"),
            text(" "),
            text("**"),
            color_element(vec![text(" "), text("?")]),
        ];
        deinject_resumed_segment_spaces(&mut elements);
        assert_eq!(elements.len(), 3);

        let elements = vec![
            container_element(ContainerType::Bold, vec![text("a")]),
            color_element(vec![text("b")]),
            anchor_element(vec![text("c")]),
            text("d"),
        ];
        assert!(element_at_path(&elements, &[0, 0]).is_some());
        assert!(element_at_path(&elements, &[1, 0]).is_some());
        assert!(element_at_path(&elements, &[2, 0]).is_some());
        assert!(element_at_path(&elements, &[3, 0]).is_none());
        assert!(element_at_path(&elements, &[]).is_none());

        let mut elements = vec![
            container_element(ContainerType::Bold, vec![text("a")]),
            color_element(vec![text("b")]),
            anchor_element(vec![text("c")]),
            text("d"),
        ];
        remove_at_path(&mut elements, &[]);
        remove_at_path(&mut elements, &[9]);
        remove_at_path(&mut elements, &[0, 0]);
        remove_at_path(&mut elements, &[1, 0]);
        remove_at_path(&mut elements, &[2, 0]);
        remove_at_path(&mut elements, &[3, 0]);
        remove_at_path(&mut elements, &[0, 9, 0]);
        assert_eq!(elements.len(), 4);
    }

    #[test]
    fn targeted_inline_format_quote_and_pipe_helpers() {
        let mut elements = vec![
            container_element(
                ContainerType::Strikethrough,
                vec![text("x"), Element::LineBreak],
            ),
            text(" a \u{2014}"),
            text(" "),
            text("--"),
        ];
        repair_quote_span_boundary_spaces(&mut elements);
        assert_eq!(elements.len(), 3);
        assert_eq!(elements[1], text("a\u{2014}"));
        assert_eq!(elements[2], text("--"));
        let mut elements = vec![
            container_element(
                ContainerType::Strikethrough,
                vec![text("x"), Element::LineBreak],
            ),
            text(" \u{2014}"),
        ];
        repair_quote_span_boundary_spaces(&mut elements);
        assert_eq!(elements.len(), 2);
        assert_eq!(elements[1], text("\u{2014}"));

        assert!(elements_start_with_pipe_row(&[
            text(" ||a"),
            text(""),
            Element::Partial(PartialElement::WikidotEmptyInlineOwner),
        ]));
        assert!(!elements_start_with_pipe_row(&[text("a")]));
        assert!(!elements_start_with_pipe_row(&[
            text("||a"),
            Element::LineBreak,
        ]));
    }

    #[test]
    fn targeted_inline_format_leading_space_and_ellipsis_helpers() {
        assert!(TextRunRef::from_elements(&[text("日本語"), text(" text")]).is_some());
        assert!(
            TextRunRef::from_elements(&[text("日本語"), Element::LineBreak]).is_none()
        );
        let mut non_text_run = [text("日本語"), Element::LineBreak];
        assert!(TextRunMut::at(&mut non_text_run, 0).is_some());
        assert!(TextRunMut::at(&mut non_text_run, 1).is_none());
        assert!(text_cow_mut(&mut non_text_run[0]).is_some());
        assert!(text_cow_mut(&mut non_text_run[1]).is_none());
        let single_text = [text("日本語")];
        let text_run = TextRunRef::from_elements(&single_text).unwrap();
        assert_eq!(text_run.without_ascii_prefix(0), vec![text("日本語")]);
        assert_eq!(text_run.without_ascii_prefix(1), vec![text("日本語")]);
        assert_eq!(text_run.without_ascii_prefix(4), vec![text("日本語")]);
        assert_eq!(text_run.without_ascii_prefix(10), vec![text("日本語")]);

        assert_eq!(
            substitute_text_space_positions("12 kg", &[2]),
            Some(format!(
                "12{}kg",
                crate::preproc::typography::WIKIDOT_TYPOGRAPHY_NBSP_SENTINEL
            ))
        );
        assert_eq!(substitute_text_space_positions("12 kg", &[1]), None);
        assert_eq!(substitute_text_space_positions("12 kg", &[99]), None);

        let mut children = vec![text(" --x")];
        assert!(strip_kept_leading_run(&mut children));
        assert_eq!(children, vec![text("--x")]);
        let mut children = vec![text(" plain")];
        assert!(!strip_kept_leading_run(&mut children));
        let mut children = vec![text("  "), text("--x")];
        assert!(strip_kept_leading_run(&mut children));
        assert_eq!(children, vec![text("--x")]);
        let mut children = vec![text("  "), text("x")];
        assert!(!strip_kept_leading_run(&mut children));

        let mut elements = vec![text("x"), text(" y")];
        assert!(strip_partial_leading_run(&mut elements, 0));
        assert_eq!(elements, vec![text("x"), text("y")]);
        let mut elements = vec![text("x"), text("  "), text("z")];
        assert!(strip_partial_leading_run(&mut elements, 0));
        assert_eq!(elements, vec![text("x"), text("z")]);
        assert!(!strip_partial_leading_run(&mut elements, 1));

        let mut elements = vec![text("1 m"), text(" b")];
        substitute_number_unit_spaces(&mut elements);
        assert!(
            matches!(&elements[0], Element::Text(value) if value.contains(crate::preproc::typography::WIKIDOT_TYPOGRAPHY_NBSP_SENTINEL))
        );

        assert_eq!(ellipsis_match_ranges("a...b. . .c"), vec![1..4, 5..10]);
        let mut elements = vec![text("a...b")];
        substitute_ellipses(&mut elements);
        assert_eq!(elements.len(), 3);
        assert_eq!(
            ellipsis_rebuilt_run(
                TextRun {
                    parts: vec![Cow::Owned("日本語".to_owned())],
                },
                &[1..2],
            ),
            vec![text("日本語")]
        );
        assert_eq!(
            ellipsis_rebuilt_run(
                TextRun {
                    parts: vec![Cow::Owned("日本語".to_owned())],
                },
                &[0..1],
            ),
            vec![text("日本語")]
        );
        let mut invalid_gap = Vec::new();
        assert!(!push_ellipsis_gap(
            &mut invalid_gap,
            &[Cow::Borrowed("日本語")],
            &[0.."日本語".len()],
            1..2,
        ));
        assert!(invalid_gap.is_empty());
        let mut gap_output = Vec::new();
        assert!(push_ellipsis_gap(
            &mut gap_output,
            &[Cow::Borrowed(""), Cow::Borrowed("a")],
            &[0..0, 0..1],
            0..1,
        ));
        assert_eq!(gap_output, vec![text("a")]);

        let mut elements = vec![text("日...語"), Element::LineBreak, text(" . . .")];
        substitute_ellipses(&mut elements);
        assert_eq!(
            elements,
            vec![
                text("日"),
                text("…"),
                text("語"),
                Element::LineBreak,
                text(" "),
                text("…"),
            ]
        );
    }

    #[test]
    fn targeted_inline_format_misc_passes() {
        assert!(!trapped_opener_at(&[text("x")], 0));
        assert!(!trapped_opener_at(&[strike(vec![text("x")])], 0));
        assert!(!repair_strike_split_close_pass(&mut vec![text("x")]));
        assert!(!repair_strike_empty_raw_at_residue_pass(&mut vec![text(
            "x"
        )]));
        assert!(!repair_strike_empty_raw_at_residue_pass(&mut vec![
            strike(vec![Element::Partial(
                PartialElement::WikidotEmptyInlineOwner
            )]),
            Element::LineBreak,
        ]));
        assert!(!repair_wikidot_scheme_star_pass(&mut vec![text("x")]));
        assert!(!repair_crossed_pass(&mut vec![text("x")]));
        assert!(!repair_fifo_triples_pass(&mut vec![text("x")]));
        assert!(!repair_same_family_pass(&mut vec![text("x")]));
        assert!(!repair_script_split_close_pass(&mut vec![text("x")]));
        assert!(!repair_monospace_link_close_pass(&mut vec![text("x")]));

        let mut trapped = vec![strike(vec![text("**"), text("x")]), text("**")];
        assert!(repair_trapped_opener_pass(&mut trapped));

        let mut elements = vec![text(" a"), text("x")];
        assert!(take_leading_ascii_space(&mut elements));
        assert_eq!(elements, vec![text("a"), text("x")]);
        assert!(!take_leading_ascii_space(&mut vec![text("x")]));
        assert!(!take_leading_ascii_space(&mut Vec::new()));
    }
    fn fuzz_pool_element(kind: usize) -> Element<'static> {
        match kind % 30 {
            0 => text("**"),
            1 => text("//"),
            2 => text("__"),
            3 => text("--"),
            4 => text("^^"),
            5 => text(",,"),
            6 => text("{{"),
            7 => text("}}"),
            8 => text("##"),
            9 => text("red|"),
            10 => text("a"),
            11 => text(" "),
            12 => text("x y"),
            13 => Element::LineBreak,
            14 => Element::LineBreaks(std::num::NonZeroU32::new(2).unwrap()),
            15 => {
                Element::Partial(PartialElement::InlineFormatOpen(InlineFormatKind::Bold))
            }
            16 => Element::Partial(PartialElement::InlineFormatClose(
                InlineFormatKind::Bold,
            )),
            17 => Element::Partial(PartialElement::InlineFormatOpen(
                InlineFormatKind::Strikethrough,
            )),
            18 => Element::Partial(PartialElement::InlineFormatClose(
                InlineFormatKind::Strikethrough,
            )),
            19 => Element::Partial(PartialElement::InlineColorOpen(
                Box::new(Cow::Borrowed("red")),
                false,
            )),
            20 => Element::Partial(PartialElement::InlineColorClose),
            21 => Element::Partial(PartialElement::InlineSpanOpen(
                AttributeMap::new(),
                Box::new(Cow::Borrowed("[[span]]")),
                false,
            )),
            22 => Element::Partial(PartialElement::InlineSpanClose(Box::new(
                Cow::Borrowed("[[/span]]"),
            ))),
            23 => Element::Partial(PartialElement::WikidotEmptyInlineOwner),
            24 => container_element(ContainerType::Bold, vec![text("b")]),
            25 => color_element(vec![text("c")]),
            26 => anchor_element(vec![text("a")]),
            27 => list_element(
                vec![ListItem::Elements {
                    elements: Box::new(vec![text("li")]),
                    attributes: AttributeMap::new(),
                }],
                false,
            ),
            28 => Element::Text(Cow::Owned(format!(
                "--{}",
                char::from(b'a' + (kind % 26) as u8)
            ))),
            _ => text("--x--"),
        }
    }

    #[test]
    fn targeted_inline_format_element_fuzz_covers_repair_branches() {
        let mut seed = 0x1234_5678_9abc_def0u64;
        let mut next = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 32) as usize
        };
        for _ in 0..4000 {
            let len = 4 + next() % 9;
            let mut elements: Vec<Element<'static>> =
                (0..len).map(|_| fuzz_pool_element(next())).collect();
            normalize_wikidot_inline_formats(&mut elements);
            let mut segment = elements.clone();
            normalize_sequence_passes(&mut segment, false);
            let mut monospace = vec![container_element(
                ContainerType::Monospace,
                elements.clone(),
            )];
            normalize_wikidot_inline_formats(&mut monospace);
            let mut dash = elements.clone();
            lower_wikidot_root_dash_runs(&mut dash);
            let mut code = elements.clone();
            lower_wikidot_code_span_text(&mut code);
            let mut frame = elements.clone();
            unwrap_frame_cut_marker_paragraphs(&mut frame);
            let mut segments_a = elements.clone();
            let mut segments_b = vec![text("--")];
            normalize_wikidot_cross_segments(&mut [&mut segments_a, &mut segments_b]);
        }
    }
    fn link_element() -> Element<'static> {
        Element::Link {
            ltype: crate::tree::LinkType::Direct,
            link: Box::new(crate::tree::LinkLocation::Url(Cow::Borrowed("ssh://x"))),
            label: Box::new(crate::tree::LinkLabel::Url),
            target: None,
        }
    }

    fn script_container(
        ctype: ContainerType,
        children: Vec<Element<'static>>,
    ) -> Element<'static> {
        container_element(ctype, children)
    }

    #[test]
    fn targeted_inline_format_remaining_helper_shapes() {
        let mut elements = vec![
            container_element(
                ContainerType::Strikethrough,
                vec![text("x"), Element::LineBreak],
            ),
            text("x"),
        ];
        repair_quote_span_boundary_spaces(&mut elements);
        assert_eq!(elements.len(), 2);

        let mut elements = vec![text("x ")];
        trim_list_end_space(&mut elements);
        assert_eq!(elements, vec![text("x")]);
        let mut elements = vec![text("  ")];
        trim_list_end_space(&mut elements);
        assert!(elements.is_empty());
        let mut elements = vec![list_element(
            vec![ListItem::SubList {
                element: Box::new(list_element(
                    vec![ListItem::Elements {
                        elements: Box::new(vec![text("x ")]),
                        attributes: AttributeMap::new(),
                    }],
                    false,
                )),
            }],
            false,
        )];
        trim_list_end_space(&mut elements);
        let mut items = vec![ListItem::SubList {
            element: Box::new(text("x")),
        }];
        trim_list_end_space_items(&mut items);
        trim_list_end_space_items(&mut []);
        let mut items = vec![ListItem::Elements {
            elements: Box::new(vec![text("x ")]),
            attributes: AttributeMap::new(),
        }];
        trim_list_end_space_items(&mut items);

        let mut elements = vec![Element::LineBreak];
        trim_item_close_break(&mut elements);
        assert!(elements.is_empty());
        let mut elements = vec![list_element(
            vec![ListItem::SubList {
                element: Box::new(list_element(
                    vec![ListItem::Elements {
                        elements: Box::new(vec![Element::LineBreak]),
                        attributes: AttributeMap::new(),
                    }],
                    false,
                )),
            }],
            false,
        )];
        trim_item_close_break(&mut elements);
        let mut items = vec![ListItem::SubList {
            element: Box::new(text("x")),
        }];
        trim_item_close_break_items(&mut items);
        trim_item_close_break_items(&mut []);
        let mut items = vec![ListItem::Elements {
            elements: Box::new(vec![Element::LineBreak]),
            attributes: AttributeMap::new(),
        }];
        trim_item_close_break_items(&mut items);

        let mut open = vec![text("a--")];
        assert!(strip_cross_boundary_dash_open(&mut open));
        assert!(!strip_cross_boundary_dash_open(&mut vec![text("a---")]));
        assert!(!strip_cross_boundary_dash_open(&mut vec![
            text("a--"),
            Element::LineBreak
        ]));
        assert!(!strip_cross_boundary_dash_open(&mut Vec::new()));
        let mut closed = vec![text("---b")];
        assert!(!strip_cross_boundary_dash_close(&mut closed));
        assert!(!strip_cross_boundary_dash_close(&mut Vec::new()));
        let mut closed = vec![text("--b")];
        assert!(strip_cross_boundary_dash_close(&mut closed));
        assert_eq!(closed, vec![text("b")]);
        let mut closed = vec![text("--")];
        assert!(strip_cross_boundary_dash_close(&mut closed));
        assert!(closed.is_empty());

        let mut output = Vec::new();
        push_edge_replacement(
            &mut output,
            &Some(PairRole::ColorOpen(Cow::Borrowed("red"), true)),
            Expansion::Color,
            &FormatShell::Color {
                color: Cow::Borrowed("red"),
                background: false,
            },
            false,
        );
        push_edge_replacement(
            &mut output,
            &Some(PairRole::ColorClose),
            Expansion::Color,
            &FormatShell::Color {
                color: Cow::Borrowed("red"),
                background: false,
            },
            false,
        );
        push_edge_replacement(
            &mut output,
            &Some(PairRole::Drop),
            Expansion::Format(InlineFormatKind::Bold),
            &FormatShell::Container {
                kind: InlineFormatKind::Bold,
                ctype: ContainerType::Bold,
                attributes: AttributeMap::new(),
            },
            false,
        );
        push_edge_replacement(
            &mut output,
            &None,
            Expansion::Color,
            &FormatShell::Color {
                color: Cow::Borrowed("red"),
                background: false,
            },
            false,
        );
        assert_eq!(output.len(), 3);

        let roles = [Some(PairRole::LiteralText("x"))];
        let mut cursor = 0;
        let applied = apply_marker_roles(vec![text("y")], &roles, &mut cursor);
        assert_eq!(applied, vec![text("x")]);

        let mut elements = vec![strike(vec![
            link_element(),
            text("x\n"),
            text("*--x"),
            text("tail"),
        ])];
        assert!(repair_strike_split_close_pass(&mut elements));
        let mut elements = vec![script_container(
            ContainerType::Superscript,
            vec![link_element(), text("x"), text("!^^!"), text("tail")],
        )];
        assert!(repair_script_split_close_pass(&mut elements));

        let mut elements = vec![
            strike(vec![
                text("x"),
                Element::Partial(PartialElement::WikidotEmptyInlineOwner),
            ]),
            text("@@x"),
        ];
        assert!(repair_strike_empty_raw_at_residue_pass(&mut elements));
        assert_eq!(elements.len(), 2);

        let mut elements = vec![text("x*"), link_element()];
        assert!(repair_wikidot_scheme_star_pass(&mut elements));
        let mut elements = vec![text("*"), link_element()];
        assert!(repair_wikidot_scheme_star_pass(&mut elements));

        assert_eq!(shed_text_pair_split("!é", "é"), Some(("!", "")));
        assert_eq!(shed_text_pair_split("!é!", "é"), Some(("!", "!")));
        assert_eq!(monospace_close_split("a}}"), None);
        assert_eq!(monospace_close_split("!}}"), Some(("!", "")));
        assert_eq!(strike_shed_close_at(&[Some(Element::LineBreak)], 0), None);
        let _ = taken_link_prefix_counts(&[Some(link_element()), None]);

        let mut flat = Vec::new();
        dash_deep_apply(vec![italics(vec![text("--")])], false, &mut flat);
        assert!(!flat.is_empty());
        assert!(dash_deep_pairs(&['x', 'y', 'z'], &[], &[]).is_empty());
        assert!(!wikidot_dash_run_elements::<'static>(5).is_empty());

        let mut elements = vec![
            Element::Table(Box::new(crate::tree::Table {
                table_type: crate::tree::TableType::Advanced,
                attributes: AttributeMap::new(),
                rows: Vec::new(),
            })),
            container_element(ContainerType::Monospace, vec![text("--x--")]),
        ];
        normalize_sequence_children(&mut elements);

        let mut elements = vec![italics(vec![text("a--")]), italics(vec![text("--b")])];
        assert!(repair_crossed_dash_shell_boundary_pass(&mut elements));

        let edge = FormatShell::Container {
            kind: InlineFormatKind::Strikethrough,
            ctype: ContainerType::Strikethrough,
            attributes: AttributeMap::new(),
        };
        assert!(matches!(
            dash_flatten_edge(&edge, true),
            Element::Partial(PartialElement::InlineFormatOpen(
                InlineFormatKind::Strikethrough
            ))
        ));
        let color_edge = FormatShell::Color {
            color: Cow::Borrowed("red"),
            background: true,
        };
        assert!(matches!(
            dash_flatten_edge(&color_edge, true),
            Element::Partial(PartialElement::InlineColorOpen(_, true))
        ));
        assert!(matches!(
            expansion_of(&color_element(vec![text("##")])),
            Some(Expansion::Color)
        ));
        assert!(
            expansion_of(&container_element(
                ContainerType::Paragraph,
                vec![text("x")]
            ))
            .is_none()
        );
    }
    #[test]
    fn targeted_inline_format_pair_and_marker_helpers() {
        let scan = build_dash_scan(&|_| None, 1, 0, false);
        assert_eq!(scan.end, 0);

        let mut attrs = AttributeMap::new();
        attrs.insert_raw(
            Cow::Borrowed(WIKIDOT_LIST_BARE_COLOR_LEAD_EOF_MARKER),
            Cow::Borrowed(""),
        );
        let list = Element::List {
            ltype: crate::tree::ListType::Bullet,
            items: Box::new(Vec::new()),
            attributes: attrs,
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let mut elements = vec![
            container_element(ContainerType::Paragraph, vec![text("lead")]),
            list,
        ];
        unwrap_wikidot_bare_color_ol_lead_paragraphs(&mut elements);
        assert_eq!(elements.len(), 2);

        let projection = [
            ProjItem::EdgeOpen(InlineFormatKind::Bold),
            ProjItem::EdgeClose(InlineFormatKind::Bold),
        ];
        let mut roles: Vec<Option<PairRole<'static>>> =
            (0..projection.len()).map(|_| None).collect();
        let _ = pair_symmetric_markers(
            &projection,
            &mut roles,
            InlineFormatKind::Bold,
            false,
            None,
            None,
            PairScopes::default(),
        );

        let projection = [ProjItem::Text("**"), ProjItem::Text("**")];
        let mut roles: Vec<Option<PairRole<'static>>> =
            (0..projection.len()).map(|_| None).collect();
        assert!(pair_symmetric_markers(
            &projection,
            &mut roles,
            InlineFormatKind::Bold,
            false,
            None,
            None,
            PairScopes {
                flags: None,
                segments: PairSegmentCtx {
                    starts: &[1],
                    padded_starts: &[],
                },
            },
        ));
        assert!(matches!(roles[0], Some(PairRole::Drop)));

        let projection = [
            ProjItem::Text("**"),
            ProjItem::EdgeOpen(InlineFormatKind::Bold),
            ProjItem::Text("x"),
            ProjItem::EdgeClose(InlineFormatKind::Bold),
            ProjItem::Text("**"),
        ];
        let mut roles: Vec<Option<PairRole<'static>>> =
            (0..projection.len()).map(|_| None).collect();
        let _ = pair_symmetric_markers(
            &projection,
            &mut roles,
            InlineFormatKind::Bold,
            false,
            None,
            None,
            PairScopes::default(),
        );
        assert!(roles.iter().any(Option::is_some));

        let projection = [ProjItem::Text("{{"), ProjItem::Text("}}")];
        let mut roles: Vec<Option<PairRole<'static>>> =
            (0..projection.len()).map(|_| None).collect();
        assert!(pair_monospace_markers(
            &projection,
            &mut roles,
            None,
            None,
            None,
            PairSegmentCtx {
                starts: &[1],
                padded_starts: &[],
            },
        ));
        let projection = [
            ProjItem::Text("{{"),
            ProjItem::Text("x"),
            ProjItem::Text("}}"),
        ];
        let mut roles: Vec<Option<PairRole<'static>>> =
            (0..projection.len()).map(|_| None).collect();
        let mut pairs = Vec::new();
        assert!(pair_monospace_markers(
            &projection,
            &mut roles,
            Some(&mut pairs),
            None,
            None,
            PairSegmentCtx::default(),
        ));
        assert_eq!(pairs.len(), 1);

        let projection = [ProjItem::ColorEdgeOpen, ProjItem::ColorEdgeClose];
        let mut roles: Vec<Option<PairRole<'static>>> =
            (0..projection.len()).map(|_| None).collect();
        let _ = pair_color_markers(&projection, &mut roles, PairSegmentCtx::default());
    }

    #[test]
    fn targeted_inline_format_deinject_and_monospace_padding_paths() {
        let mut elements = vec![text("**"), text("**"), text("**")];
        deinject_resumed_segment_spaces(&mut elements);
        assert_eq!(elements.len(), 3);

        let mut elements =
            vec![text("x"), text("{{"), text(" "), link_element(), text("}}")];
        assert!(repair_monospace_link_close_pass(&mut elements));
        assert_eq!(elements[0], text("x"));
        assert!(elements.iter().any(|element| matches!(
            element,
            Element::Container(container) if container.ctype() == ContainerType::Monospace
        )));
    }

    #[test]
    fn targeted_inline_format_segment_helpers_cover_plain_fallbacks() {
        let mut plain = text("x");
        assert!(segment_vecs_mut(&mut plain).is_empty());
        let mut sublist = list_element(
            vec![ListItem::SubList {
                element: Box::new(text("x")),
            }],
            false,
        );
        assert!(segment_vecs_mut(&mut sublist).is_empty());
        let mut cursor = 0;
        assert_eq!(
            apply_marker_stream_list(text("x"), &[], &mut cursor),
            text("x")
        );

        let mut split = vec![
            vec![Element::Partial(PartialElement::InlineFormatClose(
                InlineFormatKind::Strikethrough,
            ))],
            vec![text(" "), text("y")],
        ];
        strip_crossed_dash_closer_space(&mut split);
        assert_eq!(split[1], vec![text("y")]);
    }

    #[test]
    fn targeted_inline_format_fifo_triple_combinations() {
        let middle_inner = strike(vec![
            text("x"),
            text("**"),
            text(" "),
            text("z"),
            text("__"),
            text("tail"),
        ]);
        let mut elements = vec![
            text("**"),
            text("pre"),
            text("__"),
            text("mid"),
            middle_inner,
        ];
        assert!(repair_fifo_triples_pass(&mut elements));

        let outer_middle = italics(vec![
            text("x"),
            text("__"),
            text("z"),
            text("--"),
            text("tail"),
        ]);
        let mut elements = vec![
            text("__"),
            text("pre"),
            text("--"),
            text("mid"),
            outer_middle,
        ];
        assert!(repair_fifo_triples_pass(&mut elements));

        let continued = italics(vec![
            text("x"),
            text("**"),
            text("z"),
            text("__"),
            text("tail"),
        ]);
        let mut elements =
            vec![text("**"), text("pre"), text("__"), text("mid"), continued];
        assert!(repair_fifo_triples_pass(&mut elements));
    }

    #[test]
    fn targeted_inline_format_strike_split_close_shapes() {
        let split = strike_split_close(&[Element::LineBreak, text("\n----x")], false)
            .expect("linebreak dash closer was not split");
        assert_eq!(split.child_index, 1);
        assert_eq!(split.prefix, "\n");
        assert_eq!(split.suffix, "--x");

        let split = strike_split_close(&[Element::LineBreak, text("\n--x")], true)
            .expect("linked linebreak dash closer was not split");
        assert_eq!(split.prefix, "\n");
        assert_eq!(split.suffix, "x");

        let split = strike_split_close(&[Element::LineBreak, text("----")], false)
            .expect("trailing dash closer was not split");
        assert_eq!(split.child_index, 1);
        assert_eq!(split.prefix, "");
        assert_eq!(split.suffix, "--");

        let split = strike_split_close(&[text("x\n"), text("--")], true)
            .expect("newline text dash closer was not split");
        assert_eq!(split.child_index, 1);
        assert_eq!(split.suffix, "");

        let mut elements = vec![strike(vec![Element::LineBreak, text("\n----x")])];
        assert!(repair_strike_split_close_pass(&mut elements));
        assert!(matches!(
            &elements[0],
            Element::Container(container)
                if container.ctype() == ContainerType::Strikethrough
                    && container.elements().last().is_some_and(|element| matches!(
                        element,
                        Element::Partial(PartialElement::WikidotEmptyInlineOwner)
                    ))
        ));

        assert!(shed_text_pair_at(&Element::LineBreak, "x").is_none());
    }

    #[test]
    fn targeted_inline_format_pair_helpers_cover_edge_and_role_branches() {
        let projection = [ProjItem::EdgeClose(InlineFormatKind::Bold)];
        let mut roles = vec![None];
        let _ = pair_symmetric_markers(
            &projection,
            &mut roles,
            InlineFormatKind::Bold,
            false,
            None,
            None,
            PairScopes::default(),
        );

        let projection = [ProjItem::Text("**"), ProjItem::Text("**")];
        let mut roles = vec![None, Some(PairRole::LiteralText("x"))];
        assert!(!pair_symmetric_markers(
            &projection,
            &mut roles,
            InlineFormatKind::Bold,
            false,
            None,
            None,
            PairScopes {
                flags: None,
                segments: PairSegmentCtx {
                    starts: &[1],
                    padded_starts: &[],
                },
            },
        ));

        let projection = [
            ProjItem::Text("**"),
            ProjItem::EdgeOpen(InlineFormatKind::Bold),
            ProjItem::EdgeClose(InlineFormatKind::Bold),
            ProjItem::EdgeOpen(InlineFormatKind::Bold),
            ProjItem::Text("x"),
            ProjItem::Text("**"),
        ];
        let mut roles: Vec<Option<PairRole<'_>>> =
            projection.iter().map(|_| None).collect();
        assert!(pair_symmetric_markers(
            &projection,
            &mut roles,
            InlineFormatKind::Bold,
            false,
            None,
            None,
            PairScopes::default(),
        ));
        assert!(matches!(roles[1], Some(PairRole::LiteralMarker(_))));
        assert!(matches!(roles[2], Some(PairRole::LiteralMarker(_))));
        assert!(matches!(roles[3], Some(PairRole::LiteralMarker(_))));

        let projection = [ProjItem::Text("{{"), ProjItem::Text("}}")];
        let mut roles = vec![None, Some(PairRole::LiteralText("x"))];
        assert!(!pair_monospace_markers(
            &projection,
            &mut roles,
            None,
            None,
            None,
            PairSegmentCtx {
                starts: &[1],
                padded_starts: &[],
            },
        ));

        let projection = [
            ProjItem::Text("{{"),
            ProjItem::Text("x"),
            ProjItem::Text("}}"),
        ];
        let mut roles = vec![None, None, Some(PairRole::LiteralText("x"))];
        assert!(!pair_monospace_markers(
            &projection,
            &mut roles,
            None,
            None,
            None,
            PairSegmentCtx::default(),
        ));

        let projection = [ProjItem::ColorEdgeClose];
        let mut roles = vec![None];
        assert!(!pair_color_markers(
            &projection,
            &mut roles,
            PairSegmentCtx::default()
        ));

        let projection = [
            ProjItem::ColorEdgeOpen,
            ProjItem::Text("x"),
            ProjItem::Text("##"),
        ];
        let mut roles: Vec<Option<PairRole<'_>>> =
            projection.iter().map(|_| None).collect();
        let _ = pair_color_markers(&projection, &mut roles, PairSegmentCtx::default());

        let projection = [
            ProjItem::Text("##"),
            ProjItem::Text("red"),
            ProjItem::Text("|"),
            ProjItem::Text("x"),
            ProjItem::Text("##"),
        ];
        let mut roles = vec![Some(PairRole::LiteralText("y")), None, None, None, None];
        assert!(!pair_color_markers(
            &projection,
            &mut roles,
            PairSegmentCtx::default()
        ));

        let projection = [
            ProjItem::Text("##"),
            ProjItem::Text("red"),
            ProjItem::Text("|"),
            ProjItem::Text("##"),
        ];
        let mut roles = vec![Some(PairRole::LiteralText("y")), None, None, None];
        assert!(!pair_color_markers(
            &projection,
            &mut roles,
            PairSegmentCtx {
                starts: &[3],
                padded_starts: &[],
            },
        ));
    }

    #[test]
    fn targeted_inline_format_foster_and_segment_deep_helpers() {
        let mut single = vec![text("{{"), text("x"), text("}}")];
        let mut segments = [single.as_mut()];
        assert!(!repair_literal_marker_pairs_segments(
            &mut segments,
            true,
            0,
            &[],
        ));
        assert_eq!(single.len(), 3);

        let mut single = vec![text("{{"), text("x"), text("}}")];
        let mut segments = [single.as_mut()];
        assert!(!repair_literal_marker_pairs_segments_with_foster(
            &mut segments,
            true,
            0,
            0,
        ));

        let mut head = vec![text("**"), text("x")];
        let mut tail = vec![text("**")];
        let mut segments = [head.as_mut(), tail.as_mut()];
        assert!(repair_literal_marker_pairs_segments_with_foster(
            &mut segments,
            false,
            1,
            0,
        ));

        let mut native = vec![
            list_element(
                vec![ListItem::Elements {
                    elements: Box::new(vec![text("**"), text("x")]),
                    attributes: AttributeMap::new(),
                }],
                false,
            ),
            text("tail"),
        ];
        let mut tail = vec![text("**")];
        let mut segments = [native.as_mut(), tail.as_mut()];
        assert!(repair_literal_marker_pairs_segments_with_foster(
            &mut segments,
            false,
            1,
            0,
        ));
    }

    #[test]
    fn targeted_inline_format_color_and_dash_edge_helpers() {
        assert!(dash_flatten_shell_parts(&text("plain")).is_none());
        let mut attributes = AttributeMap::new();
        attributes.insert("data-test", Cow::Borrowed(""));
        let attributed_container = Element::Container(Box::new(Container::new(
            ContainerType::Bold,
            vec![text("--")],
            attributes,
        )));
        assert!(dash_flatten_shell_parts(&attributed_container).is_none());
        assert!(!strip_trailing_dash_marker(&mut vec![text("x")]));
        assert!(!strip_trailing_dash_marker(&mut vec![Element::LineBreak]));
        assert!(!strip_leading_dash_marker(&mut vec![text("x")]));
        assert!(!strip_leading_dash_marker(&mut vec![Element::LineBreak]));
        let mut trailing_marker = vec![text("--")];
        assert!(strip_trailing_dash_marker(&mut trailing_marker));
        assert!(trailing_marker.is_empty());
        let mut output = Vec::new();
        push_edge_replacement(
            &mut output,
            &None,
            Expansion::Color,
            &FormatShell::Container {
                kind: InlineFormatKind::Bold,
                ctype: ContainerType::Bold,
                attributes: AttributeMap::new(),
            },
            true,
        );
        assert!(output.is_empty());

        let mut elements = vec![text("a"), text("b--")];
        assert!(strip_cross_boundary_dash_open(&mut elements));
        assert_eq!(elements, vec![text("a"), text("b")]);
        let mut triple = vec![text("---"), text("b--")];
        assert!(!strip_cross_boundary_dash_open(&mut triple));
        let mut odd = vec![text("a--"), text("b--")];
        assert!(!strip_cross_boundary_dash_open(&mut odd));

        let mut flat = Vec::new();
        dash_deep_apply(vec![italics(vec![text("x")])], false, &mut flat);
        assert_eq!(flat.len(), 1);

        let mut input = vec![Some(text("x"))];
        assert!(truncate_strike_deep(&mut input, 0).is_none());
        let mut input = vec![Some(italics(vec![text("x")]))];
        assert!(truncate_strike_deep(&mut input, 0).is_none());
        let mut input = vec![Some(strike(vec![text("----")]))];
        assert!(truncate_strike_deep(&mut input, 0).is_none());
        let mut input = vec![Some(strike(vec![italics(vec![text(" --x")])]))];
        assert!(truncate_strike_deep(&mut input, 0).is_none());
        let mut input = vec![Some(strike(vec![
            italics(vec![text("x --y")]),
            Element::HorizontalRule,
        ]))];
        assert!(truncate_strike_deep(&mut input, 0).is_none());

        let mut input = vec![Some(text("----"))];
        let scan = build_dash_scan(
            &|index| input.get(index).and_then(Option::as_ref),
            input.len(),
            0,
            false,
        );
        let mut output = Vec::new();
        emit_dash_pairs(&mut input, &scan, &[(0, 2)], &mut output);
        assert!(output.is_empty());

        let mut input = vec![Some(text(" ")), Some(strike(vec![text("y")]))];
        let scan = build_dash_scan(
            &|index| input.get(index).and_then(Option::as_ref),
            input.len(),
            0,
            false,
        );
        let mut output = Vec::new();
        assert!(
            expand_dash_strike_container(&mut input, 0, &scan, &mut output).is_none()
        );
    }
}

#[cfg(test)]
mod coverage_batch5_inline_format_tests {
    use super::*;
    use crate::tree::{Element, PartialElement, Table, TableType};
    use std::borrow::Cow;

    fn text(value: &'static str) -> Element<'static> {
        Element::Text(Cow::Borrowed(value))
    }

    fn strike(children: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Strikethrough,
            children,
            AttributeMap::new(),
        )))
    }

    fn italics(children: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Italics,
            children,
            AttributeMap::new(),
        )))
    }

    fn bare_table(table_type: TableType) -> Element<'static> {
        Element::Table(Box::new(Table {
            table_type,
            attributes: AttributeMap::new(),
            rows: Vec::new(),
        }))
    }

    #[test]
    fn normalize_sequence_children_sees_advanced_table() {
        let mut elements = vec![bare_table(TableType::Advanced)];
        normalize_sequence_children(&mut elements);
        assert_eq!(elements.len(), 1);

        let mut simple = vec![bare_table(TableType::Simple)];
        normalize_sequence_children(&mut simple);
        assert_eq!(simple.len(), 1);
    }

    #[test]
    fn fifo_triples_cover_outer_inner_and_empty_between_closes() {
        let inner = strike(vec![
            text("x"),
            text("__"),
            text("z"),
            text("**"),
            text("tail"),
        ]);
        let mut elements = vec![text("__"), text("pre"), text("**"), text("mid"), inner];
        assert!(repair_fifo_triples_pass(&mut elements));

        let against_inner = strike(vec![text("x"), text("**"), text("__"), text("tail")]);
        let mut elements = vec![
            text("**"),
            text("pre"),
            text("__"),
            text("mid"),
            against_inner,
        ];
        assert!(repair_fifo_triples_pass(&mut elements));

        let against_middle =
            italics(vec![text("x"), text("__"), text("--"), text("tail")]);
        let mut elements = vec![
            text("__"),
            text("pre"),
            text("--"),
            text("mid"),
            against_middle,
        ];
        assert!(repair_fifo_triples_pass(&mut elements));
    }

    #[test]
    fn strike_split_close_skips_short_linebreak_dash_run() {
        assert!(
            strike_split_close(&[Element::LineBreak, text("\n--x")], false).is_none()
        );
    }

    #[test]
    fn pair_crossing_dash_runs_tracks_text_placeholder() {
        let mut elements = vec![text("--a"), text("b--")];
        assert!(pair_crossing_dash_runs(&mut elements, &[1]));
    }

    #[test]
    fn foster_pair_with_non_text_opener_reverts_literal() {
        let mut head = vec![Element::Container(Box::new(Container::new(
            ContainerType::Bold,
            vec![Element::Partial(PartialElement::InlineSpanOpen(
                AttributeMap::new(),
                Box::new(cow!("")),
                false,
            ))],
            AttributeMap::new(),
        )))];
        let mut tail = vec![text("y"), text("**")];
        let mut segments = [head.as_mut(), tail.as_mut()];
        assert!(repair_literal_marker_pairs_segments_with_foster(
            &mut segments,
            false,
            1,
            0,
        ));
    }

    #[test]
    fn pair_color_markers_waits_out_nested_color_events() {
        let projection = [
            ProjItem::ColorEdgeOpen,
            ProjItem::ColorEventOpen,
            ProjItem::ColorEventClose,
            ProjItem::ColorEdgeClose,
        ];
        let mut roles: Vec<Option<PairRole<'static>>> =
            (0..projection.len()).map(|_| None).collect();
        assert!(!pair_color_markers(
            &projection,
            &mut roles,
            PairSegmentCtx::default(),
        ));
    }
}
