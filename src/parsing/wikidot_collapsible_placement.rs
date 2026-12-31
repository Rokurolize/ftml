use crate::preproc::quote_depth_and_body;
use crate::tree::{
    AttributeMap, ColorElement, Container, ContainerType, Element, ListItem, ListType,
    WIKIDOT_HEADING_COLLAPSIBLE_BODY_MARKER, WIKIDOT_HEADING_COLLAPSIBLE_LINE_END_MARKER,
    WIKIDOT_HEADING_COLLAPSIBLE_TAIL_MARKER,
};

pub(crate) fn repair_wikidot_collapsible_placement<'t>(
    elements: &mut Vec<Element<'t>>,
    footnotes: &mut Vec<Vec<Element<'t>>>,
    source: &str,
    has_footnote_block: &mut bool,
) {
    retain_cross_line_empty_div_list(elements, source);
    let lower_source = source.to_ascii_lowercase();
    let has_collapsible = lower_source.contains("[[collapsible");
    let has_toc = lower_source.contains("[[toc");
    if has_toc && source_has_swallowed_toc_break(source) {
        insert_break_after_root_toc(elements);
    }
    if !has_collapsible && !has_toc {
        return;
    }

    if has_collapsible {
        visit_elements_mut(elements, unwrap_literal_div_tail_after_collapsible);
    }
    if has_collapsible {
        let flags = swapped_collapsible_region_flags(source);
        if flags.iter().any(|flag| *flag) {
            repair_swapped_align_collapsible_breaks(elements, &flags);
        }
    }
    if source.contains('>') {
        repair_quote_elements(elements, source, false);
    }
    if has_collapsible && source_has_nonempty_heading_collapsible(source) {
        visit_elements_mut(elements, flatten_nested_heading_label);
        visit_elements_mut(elements, unwrap_heading_collapsible_list_follower_spans);
    }
    if has_collapsible && source_has_heading_collapsible(source) {
        paragraph_heading_collapsible_continuation(elements);
    }
    if has_collapsible {
        repair_footnote_shapes(elements, footnotes, has_footnote_block);
    }
}

fn visit_elements_mut<'t>(
    elements: &mut Vec<Element<'t>>,
    transform: fn(&mut Vec<Element<'t>>),
) {
    transform(elements);
    for element in elements {
        match element {
            Element::Container(container) => {
                visit_elements_mut(container.elements_mut(), transform)
            }
            Element::Anchor { elements, .. } => visit_elements_mut(elements, transform),
            Element::Color(color) => {
                let ColorElement { elements, .. } = color.as_mut();
                visit_elements_mut(elements, transform)
            }
            Element::Collapsible(collapsible) => {
                visit_elements_mut(&mut collapsible.elements, transform)
            }
            Element::Include(include) => {
                visit_elements_mut(&mut include.elements, transform)
            }
            Element::WikidotBlockFrame(frame) => {
                visit_elements_mut(&mut frame.children, transform)
            }
            Element::List { items, .. } => {
                for item in items.iter_mut() {
                    match item {
                        ListItem::Elements { elements, .. } => {
                            visit_elements_mut(elements, transform)
                        }
                        ListItem::SubList { .. } => {}
                    }
                }
            }
            Element::DefinitionList(items) => {
                for item in items {
                    visit_elements_mut(&mut item.key_elements, transform);
                    visit_elements_mut(&mut item.value_elements, transform);
                }
            }
            Element::Table(table) => {
                for row in &mut table.rows {
                    for cell in &mut row.cells {
                        visit_elements_mut(&mut cell.elements, transform);
                    }
                }
            }
            Element::TabView(items) => {
                for item in items {
                    visit_elements_mut(item.elements_mut(), transform);
                }
            }
            _ => {}
        }
    }
}

fn find_source_token(
    source: &str,
    tokens: &[&str],
    from: usize,
) -> Option<(usize, usize)> {
    tokens
        .iter()
        .filter_map(|token| {
            source[from..]
                .find(token)
                .map(|at| (from + at, token.len()))
        })
        .min_by_key(|(at, _)| *at)
}

fn swapped_collapsible_region_flags(source: &str) -> Vec<bool> {
    let lower = source.to_ascii_lowercase();
    let mut flags = Vec::new();
    let mut from = 0;
    while let Some((open_at, open_len)) =
        find_source_token(&lower, &["[[collapsible"], from)
    {
        flags.push(swapped_region_after_collapsible_open(
            &lower,
            open_at + open_len,
        ));
        from = open_at + open_len;
    }
    flags
}

fn swapped_region_after_collapsible_open(lower: &str, from: usize) -> bool {
    let Some((close1_at, close1_len)) =
        find_source_token(lower, &["[[/=]]", "[[/==]]", "[[/>]]", "[[/<]]"], from)
    else {
        return false;
    };
    let open2_from = close1_at + close1_len;
    let Some((open2_at, open2_len)) =
        find_source_token(lower, &["[[=]]", "[[==]]", "[[>]]", "[[<]]"], open2_from)
    else {
        return false;
    };
    let between = &lower[open2_from..open2_at];
    if between
        .split('\n')
        .skip(1)
        .take(between.matches('\n').count().saturating_sub(1))
        .any(|line| line.trim().is_empty())
    {
        return false;
    }
    let Some((close2_at, _)) = find_source_token(
        lower,
        &["[[/=]]", "[[/==]]", "[[/>]]", "[[/<]]"],
        open2_at + open2_len,
    ) else {
        return false;
    };
    let Some((collapsible_close_at, _)) =
        find_source_token(lower, &["[[/collapsible]]"], open2_at + open2_len)
    else {
        return false;
    };
    close2_at < collapsible_close_at
}

fn repair_swapped_align_collapsible_breaks<'t>(
    elements: &mut Vec<Element<'t>>,
    flags: &[bool],
) {
    let mut region = 0usize;
    repair_swapped_walk(elements, flags, &mut region);
}

fn repair_swapped_walk<'t>(
    elements: &mut Vec<Element<'t>>,
    flags: &[bool],
    region: &mut usize,
) {
    let mut index = 0;
    while index < elements.len() {
        let (is_region, empty_content) = match &elements[index] {
            Element::WikidotBlockFrame(frame) => {
                let is_content =
                    frame.attributes.get().get("class").is_some_and(|class| {
                        class.as_ref() == "collapsible-block-content"
                    });
                (
                    is_content,
                    is_content
                        && frame.children.is_empty()
                        && frame.collapsible_link.is_none(),
                )
            }
            Element::Collapsible(collapsible) => (true, collapsible.elements.is_empty()),
            _ => (false, false),
        };
        let swapped = if is_region {
            let flag = flags.get(*region).copied().unwrap_or(false);
            *region += 1;
            flag
        } else {
            false
        };
        if swapped
            && empty_content
            && matches!(
                elements.get(index + 1),
                Some(Element::Container(container))
                    if matches!(container.ctype(), ContainerType::Align(_))
            )
        {
            elements.insert(index + 1, Element::LineBreak);
        }
        repair_swapped_walk_into(&mut elements[index], flags, region);
        index += 1;
    }
}

fn repair_swapped_walk_into<'t>(
    element: &mut Element<'t>,
    flags: &[bool],
    region: &mut usize,
) {
    match element {
        Element::Container(container) => {
            repair_swapped_walk(container.elements_mut(), flags, region)
        }
        Element::Anchor { elements, .. } => repair_swapped_walk(elements, flags, region),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_mut();
            repair_swapped_walk(elements, flags, region)
        }
        Element::Collapsible(collapsible) => {
            repair_swapped_walk(&mut collapsible.elements, flags, region)
        }
        Element::Include(include) => {
            repair_swapped_walk(&mut include.elements, flags, region)
        }
        Element::WikidotBlockFrame(frame) => {
            repair_swapped_walk(&mut frame.children, flags, region)
        }
        Element::List { items, .. } => {
            for item in items.iter_mut() {
                if let ListItem::Elements { elements, .. } = item {
                    repair_swapped_walk(elements, flags, region);
                }
            }
        }
        Element::DefinitionList(items) => {
            for item in items {
                repair_swapped_walk(&mut item.key_elements, flags, region);
                repair_swapped_walk(&mut item.value_elements, flags, region);
            }
        }
        Element::Table(table) => {
            for row in &mut table.rows {
                for cell in &mut row.cells {
                    repair_swapped_walk(&mut cell.elements, flags, region);
                }
            }
        }
        Element::TabView(items) => {
            for item in items {
                repair_swapped_walk(item.elements_mut(), flags, region);
            }
        }
        _ => {}
    }
}

fn unwrap_literal_div_tail_after_collapsible<'t>(elements: &mut Vec<Element<'t>>) {
    let mut index = 0;
    while index + 1 < elements.len() {
        let unwrap = matches!(elements[index], Element::Collapsible { .. })
            && matches!(
                &elements[index + 1],
                Element::Container(container)
                    if container.ctype() == ContainerType::Paragraph
                        && paragraph_is_literal_div_pair(container.elements())
            );
        if unwrap {
            let Element::Container(container) = elements.remove(index + 1) else {
                unreachable!();
            };
            let children: Vec<Element<'t>> = (*container).into();
            let count = children.len();
            elements.splice(index + 1..index + 1, children);
            index += count + 1;
        } else {
            index += 1;
        }
    }
}

fn paragraph_is_literal_div_pair(elements: &[Element<'_>]) -> bool {
    elements.len() >= 2
        && matches!(
            elements.first(),
            Some(Element::Text(text)) if text.eq_ignore_ascii_case("[[div]]")
        )
        && elements[1..]
            .iter()
            .any(|element| matches!(element, Element::Text(text) if text.eq_ignore_ascii_case("[[/div]]")))
}

fn flatten_nested_heading_label<'t>(elements: &mut Vec<Element<'t>>) {
    for element in elements {
        let Element::Container(header) = element else {
            continue;
        };
        if !matches!(header.ctype(), ContainerType::Header(_)) {
            continue;
        }
        let replacement = if header.elements().len() == 1 {
            match &header.elements()[0] {
                Element::Container(span)
                    if span.ctype() == ContainerType::Span
                        && span.elements().len() == 1 =>
                {
                    match &span.elements()[0] {
                        Element::Container(label)
                            if label.ctype() == ContainerType::HeadingLabel =>
                        {
                            Some(Element::Container(label.clone()))
                        }
                        _ => None,
                    }
                }
                _ => None,
            }
        } else {
            None
        };
        if let Some(replacement) = replacement {
            header.elements_mut()[0] = replacement;
        }
    }
}

#[allow(clippy::ptr_arg)]
fn unwrap_heading_collapsible_list_follower_spans<'t>(elements: &mut Vec<Element<'t>>) {
    for index in 3..elements.len() {
        let preceded_by_heading_collapsible_body = matches!(
            &elements[index - 3],
            Element::Container(header) if matches!(header.ctype(), ContainerType::Header(_))
        ) && matches!(
            &elements[index - 2],
            Element::WikidotBlockFrame(frame)
                if frame
                    .attributes
                    .get()
                    .get("class")
                    .is_some_and(|class| class.as_ref() == "collapsible-block")
        ) && matches!(
            &elements[index - 1],
            Element::Container(paragraph)
                if paragraph.ctype() == ContainerType::Paragraph
                    && matches!(
                        paragraph.elements(),
                        [Element::Container(span)]
                            if span.ctype() == ContainerType::Span
                                && span.attributes().is_effectively_empty()
                    )
        );
        if preceded_by_heading_collapsible_body
            && let Element::List { items, .. } = &mut elements[index]
        {
            unwrap_leaked_heading_span_in_list_items(items);
        }
    }
}

fn unwrap_leaked_heading_span_in_list_items<'t>(items: &mut [ListItem<'t>]) {
    for item in items {
        match item {
            ListItem::Elements { elements, .. } => {
                if let [Element::Container(span)] = elements.as_mut_slice()
                    && span.ctype() == ContainerType::Span
                    && span.attributes().is_effectively_empty()
                {
                    let inner = std::mem::take(span.elements_mut());
                    **elements = inner;
                }
            }
            ListItem::SubList { element } => {
                if let Element::List { items, .. } = element.as_mut() {
                    unwrap_leaked_heading_span_in_list_items(items);
                }
            }
        }
    }
}

fn source_has_nonempty_heading_collapsible(source: &str) -> bool {
    for line in normalized_lines(source) {
        let line = line.trim_start();
        let plus_count = line.bytes().take_while(|byte| *byte == b'+').count();
        if plus_count == 0 {
            continue;
        }
        let rest = line[plus_count..].trim_start().to_ascii_lowercase();
        if !rest.starts_with("[[collapsible") {
            continue;
        }
        let Some(open_close) = rest.find("]]") else {
            continue;
        };
        let head = &rest[..open_close + 2];
        if head != "[[collapsible]]" && !head.starts_with("[[collapsible ") {
            continue;
        }
        let after_open = &rest[open_close + 2..];
        let Some(close_start) = after_open.find("[[/collapsible]]") else {
            continue;
        };
        if !after_open[..close_start].trim().is_empty() {
            return true;
        }
    }
    false
}

fn retain_cross_line_empty_div_list<'t>(elements: &mut Vec<Element<'t>>, source: &str) {
    let Some(ltype) = cross_line_empty_div_list_type(source) else {
        return;
    };
    if matches!(elements.first(), Some(Element::List { .. })) {
        return;
    }
    elements.insert(
        0,
        Element::List {
            ltype,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(Vec::new()),
                attributes: AttributeMap::new(),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        },
    );
}

fn cross_line_empty_div_list_type(source: &str) -> Option<ListType> {
    let normalized = source.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines = normalized.lines();
    let first = lines.next()?.trim_end_matches([' ', '\t']);
    let ltype = match first {
        "# [[div]]" => ListType::Numbered,
        "* [[div]]" => ListType::Bullet,
        _ => return None,
    };
    let second = lines.next().unwrap_or("");
    second
        .to_ascii_lowercase()
        .starts_with("[[/div]]")
        .then_some(ltype)
}

fn source_has_swallowed_toc_break(source: &str) -> bool {
    let normalized = source.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.lines().collect();
    for index in 0..lines.len().saturating_sub(1) {
        let line = lines[index];
        let lower = line.to_ascii_lowercase();
        if !lower.starts_with("[[toc")
            || !lower[5..]
                .chars()
                .next()
                .is_some_and(|ch| ch == ']' || ch.is_whitespace())
        {
            continue;
        }
        let Some(close) = lower.find("]]") else {
            continue;
        };
        let after = &line[close + 2..];
        if after.is_empty() || !after.bytes().all(|byte| matches!(byte, b' ' | b'\t')) {
            continue;
        }
        let next = lines[index + 1];
        let definition = next.strip_prefix(": ").or_else(|| next.strip_prefix(":\t"));
        let Some(term) = definition else {
            continue;
        };
        if term.trim().is_empty() {
            continue;
        }
        if lines[index + 2..].iter().all(|line| line.trim().is_empty()) {
            return true;
        }
    }
    false
}

fn insert_break_after_root_toc<'t>(elements: &mut Vec<Element<'t>>) {
    let Some(index) = elements
        .iter()
        .position(|element| matches!(element, Element::TableOfContents { .. }))
    else {
        return;
    };
    if matches!(elements.get(index + 1), Some(Element::LineBreak)) {
        return;
    }
    elements.insert(index + 1, Element::LineBreak);
}

fn normalized_lines(source: &str) -> Vec<String> {
    source
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .lines()
        .map(str::to_owned)
        .collect()
}

fn source_has_quote_text_then_collapsible(source: &str) -> bool {
    let lines = normalized_lines(source);
    for pair in lines.windows(2) {
        let (first_depth, first) = quote_depth_and_body(&pair[0]);
        let (second_depth, second) = quote_depth_and_body(&pair[1]);
        if first_depth == 0 || second_depth != first_depth {
            continue;
        }
        let first_trimmed = first.trim_start();
        let second = second.trim_start().to_ascii_lowercase();
        if first.trim().is_empty()
            || first_trimmed.starts_with(['#', '*', '+', '=', ':', ';'])
            || first_trimmed.starts_with("[[")
            || empty_collapsible_tail(&second).is_none()
        {
            continue;
        }
        return true;
    }
    false
}

fn source_has_literal_quote_collapsible_continuation(source: &str) -> bool {
    let lines = normalized_lines(source);
    for pair in lines.windows(2) {
        let first = pair[0].trim_start();
        let second = pair[1].trim_start().to_ascii_lowercase();
        if first.starts_with("> ")
            && !first.starts_with(">>")
            && first.len() > 2
            && second
                .strip_prefix("> > ")
                .is_some_and(|rest| empty_collapsible_tail(rest).is_some())
        {
            return true;
        }
    }
    false
}

fn empty_collapsible_tail(rest: &str) -> Option<&str> {
    if !rest.starts_with("[[collapsible") {
        return None;
    }
    let open_close = rest.find("]]")?;
    let head = &rest[..open_close + 2];
    let valid_head = head == "[[collapsible]]"
        || (head.starts_with("[[collapsible ")
            && head.ends_with("]]")
            && head.len() > "[[collapsible ]]".len());
    if !valid_head {
        return None;
    }
    rest[open_close + 2..].strip_prefix("[[/collapsible]]")
}

fn source_has_quote_list_empty_collapsible_tail(source: &str) -> bool {
    for line in normalized_lines(source) {
        let (depth, body) = quote_depth_and_body(&line);
        if depth == 0 {
            continue;
        }
        let body = body.trim_start();
        let Some(rest) = body
            .strip_prefix('#')
            .or_else(|| body.strip_prefix('*'))
            .map(str::trim_start)
        else {
            continue;
        };
        let lower = rest.to_ascii_lowercase();
        if empty_collapsible_tail(&lower).is_some_and(|tail| !tail.trim().is_empty()) {
            return true;
        }
    }
    false
}

fn source_has_quoted_nonempty_collapsible_tail(source: &str) -> bool {
    for line in normalized_lines(source) {
        let (depth, body) = quote_depth_and_body(&line);
        if depth == 0 {
            continue;
        }
        let mut body = body.trim_start();
        if let Some(rest) = body
            .strip_prefix('#')
            .or_else(|| body.strip_prefix('*'))
            .map(str::trim_start)
        {
            body = rest;
        }
        let lower = body.to_ascii_lowercase();
        let Some(open_start) = lower.find("[[collapsible") else {
            continue;
        };
        let lower = &lower[open_start..];
        let Some(open_close) = lower.find("]]") else {
            continue;
        };
        let head = &lower[..open_close + 2];
        if head != "[[collapsible]]" && !head.starts_with("[[collapsible ") {
            continue;
        }
        let after_open = &lower[open_close + 2..];
        let Some(close_start) = after_open.find("[[/collapsible]]") else {
            continue;
        };
        let inline_body = &after_open[..close_start];
        let tail = &after_open[close_start + "[[/collapsible]]".len()..];
        if !inline_body.trim().is_empty() && !tail.trim().is_empty() {
            return true;
        }
    }
    false
}

#[derive(Copy, Clone)]
struct QuoteRepairFlags {
    empty_list_tail: bool,
    nonempty_collapsible_tail: bool,
    text_then_collapsible: bool,
    literal_continuation: bool,
}

fn repair_quote_elements<'t>(
    elements: &mut Vec<Element<'t>>,
    source: &str,
    in_quote: bool,
) {
    let flags = QuoteRepairFlags {
        empty_list_tail: source_has_quote_list_empty_collapsible_tail(source),
        nonempty_collapsible_tail: source_has_quoted_nonempty_collapsible_tail(source),
        text_then_collapsible: source_has_quote_text_then_collapsible(source),
        literal_continuation: source_has_literal_quote_collapsible_continuation(source),
    };
    repair_quote_elements_inner(elements, in_quote, flags);
}

fn repair_quote_elements_inner<'t>(
    elements: &mut Vec<Element<'t>>,
    in_quote: bool,
    flags: QuoteRepairFlags,
) {
    if in_quote {
        repair_quote_vector(elements, flags);
    }
    for element in &mut *elements {
        let enters_quote = matches!(
            element,
            Element::Container(container) if container.ctype() == ContainerType::Blockquote
        );
        let child_in_quote = in_quote || enters_quote;
        match element {
            Element::Container(container) => repair_quote_elements_inner(
                container.elements_mut(),
                child_in_quote,
                flags,
            ),
            Element::Anchor { elements, .. } => {
                repair_quote_elements_inner(elements, child_in_quote, flags)
            }
            Element::Color(color) => {
                let ColorElement { elements, .. } = color.as_mut();
                repair_quote_elements_inner(elements, child_in_quote, flags)
            }
            Element::Collapsible(collapsible) => repair_quote_elements_inner(
                &mut collapsible.elements,
                child_in_quote,
                flags,
            ),
            Element::Include(include) => {
                repair_quote_elements_inner(&mut include.elements, child_in_quote, flags)
            }
            Element::WikidotBlockFrame(frame) => {
                repair_quote_elements_inner(&mut frame.children, child_in_quote, flags)
            }
            Element::List { items, .. } => {
                for item in items.iter_mut() {
                    match item {
                        ListItem::Elements { elements, .. } => {
                            repair_quote_elements_inner(elements, child_in_quote, flags)
                        }
                        ListItem::SubList { .. } => {}
                    }
                }
            }
            Element::DefinitionList(items) => {
                for item in items {
                    repair_quote_elements_inner(
                        &mut item.key_elements,
                        child_in_quote,
                        flags,
                    );
                    repair_quote_elements_inner(
                        &mut item.value_elements,
                        child_in_quote,
                        flags,
                    );
                }
            }
            Element::Table(table) => {
                for row in &mut table.rows {
                    for cell in &mut row.cells {
                        repair_quote_elements_inner(
                            &mut cell.elements,
                            child_in_quote,
                            flags,
                        );
                    }
                }
            }
            Element::TabView(items) => {
                for item in items {
                    repair_quote_elements_inner(
                        item.elements_mut(),
                        child_in_quote,
                        flags,
                    );
                }
            }
            _ => {}
        }
    }
}

fn repair_quote_vector<'t>(elements: &mut Vec<Element<'t>>, flags: QuoteRepairFlags) {
    if flags.empty_list_tail {
        relocate_empty_collapsible_list_tail(elements);
    }
    if flags.nonempty_collapsible_tail {
        restore_quoted_collapsible_bodies(elements);
    }
    unwrap_heading_tail_paragraphs(elements);
    paragraph_heading_body_continuation(elements);
    if flags.text_then_collapsible {
        wrap_text_before_collapsible(elements);
    }
    if flags.literal_continuation {
        unwrap_literal_continuation_paragraph(elements);
    }
    wrap_toc_tails(elements);
}

fn inline_tail_element(element: &Element<'_>) -> bool {
    element.paragraph_safe()
        && !matches!(element, Element::LineBreak | Element::LineBreaks(_))
}

fn relocate_empty_collapsible_list_tail<'t>(elements: &mut Vec<Element<'t>>) {
    let mut index = 0;
    while index < elements.len() {
        let mut tail = None;
        if let Element::List { items, .. } = &mut elements[index]
            && items.len() == 1
            && let ListItem::Elements {
                elements: item_elements,
                ..
            } = &mut items[0]
            && item_elements.len() == 1
            && let Some(Element::Collapsible(collapsible)) = item_elements.first_mut()
            && collapsible.elements.len() == 1
            && matches!(
                collapsible.elements.first(),
                Some(Element::Container(container))
                    if container.ctype() == ContainerType::Paragraph
            )
        {
            let Element::Container(container) = collapsible.elements.remove(0) else {
                unreachable!();
            };
            tail = Some(container.elements().to_vec());
        }
        if let Some(tail) = tail {
            elements.splice(index + 1..index + 1, tail);
            index += 1;
        }
        index += 1;
    }
}

fn restore_quoted_collapsible_bodies<'t>(elements: &mut Vec<Element<'t>>) {
    let mut index = 0;
    while index < elements.len() {
        let Some(body_empty) = (match &elements[index] {
            Element::Collapsible(collapsible) => Some(collapsible.elements.is_empty()),
            _ => None,
        }) else {
            index += 1;
            continue;
        };
        if index > 0
            && let Element::Text(lead) = &mut elements[index - 1]
            && lead.ends_with([' ', '\t'])
        {
            let trimmed = lead.trim_end_matches([' ', '\t']);
            let mut updated = String::with_capacity(trimmed.len() + 1);
            updated.push_str(trimmed);
            updated.push('\n');
            *lead = std::borrow::Cow::Owned(updated);
        }
        let newline = matches!(
            elements.get(index + 1),
            Some(Element::Text(text)) if text.as_ref() == "\n"
        );
        let body_index = index + 1 + usize::from(newline);
        if !body_empty {
            if newline && elements.get(body_index).is_some_and(inline_tail_element) {
                elements.remove(index + 1);
            }
            index += 1;
            continue;
        }
        let inline_count = elements[body_index..]
            .iter()
            .take_while(|element| inline_tail_element(element))
            .count();
        if inline_count >= 2 {
            let body = elements.remove(body_index);
            if newline {
                elements.remove(index + 1);
            }
            let Element::Collapsible(collapsible) = &mut elements[index] else {
                unreachable!();
            };
            collapsible.elements = vec![Element::Container(Box::new(Container::new(
                ContainerType::Paragraph,
                vec![body],
                AttributeMap::new(),
            )))];
        }
        index += 1;
    }
}

fn unwrap_heading_tail_paragraphs<'t>(elements: &mut Vec<Element<'t>>) {
    let mut index = 0;
    while index < elements.len() {
        let unwrap = matches!(
            &elements[index],
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
                    && container
                        .attributes()
                        .get()
                        .contains_key(WIKIDOT_HEADING_COLLAPSIBLE_TAIL_MARKER)
        );
        if unwrap {
            let Element::Container(container) = elements.remove(index) else {
                unreachable!();
            };
            let children: Vec<Element<'t>> = (*container).into();
            let count = children.len();
            elements.splice(index..index, children);
            index += count;
        } else {
            index += 1;
        }
    }
}

fn source_has_heading_collapsible(source: &str) -> bool {
    normalized_lines(source).into_iter().any(|line| {
        let (_, body) = quote_depth_and_body(&line);
        let trimmed = body.trim_start();
        let pluses = trimmed.bytes().take_while(|byte| *byte == b'+').count();
        if !(1..=6).contains(&pluses) {
            return false;
        }
        let mut rest = &trimmed[pluses..];
        if let Some(after_star) = rest.strip_prefix('*') {
            rest = after_star;
        }
        if !rest.starts_with([' ', '\t']) {
            return false;
        }
        rest.to_ascii_lowercase().contains("[[collapsible")
    })
}

fn paragraph_heading_collapsible_continuation<'t>(elements: &mut Vec<Element<'t>>) {
    let mut index = 1;
    while index < elements.len() {
        let follows_collapsible = match &elements[index - 1] {
            Element::Collapsible(_) => true,
            Element::WikidotBlockFrame(frame) => frame
                .attributes
                .get()
                .get("class")
                .is_some_and(|class| class.as_ref().starts_with("collapsible-block")),
            _ => false,
        };
        let convert = follows_collapsible
            && matches!(
                &elements[index],
                Element::Container(container)
                    if container.ctype() == ContainerType::Span
                        && container.attributes().get().is_empty()
                        && matches!(container.elements().first(), Some(Element::LineBreak))
                        && container.elements().len() > 1
            );
        if convert {
            let Element::Container(mut span) = elements.remove(index) else {
                unreachable!();
            };
            let children = span.elements_mut();
            children.remove(0);
            if matches!(children.first(), Some(Element::Text(text)) if text.starts_with('\n'))
            {
                let Some(Element::Text(text)) = children.first_mut() else {
                    unreachable!();
                };
                text.to_mut().remove(0);
                if text.is_empty() {
                    children.remove(0);
                }
            }
            elements.insert(
                index,
                Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    vec![Element::Container(span)],
                    AttributeMap::new(),
                ))),
            );
        }
        index += 1;
    }
}

fn paragraph_heading_body_continuation<'t>(elements: &mut Vec<Element<'t>>) {
    let mut index = 1;
    while index < elements.len() {
        let convert = matches!(
            &elements[index - 1],
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
                    && container
                        .attributes()
                        .get()
                        .contains_key(WIKIDOT_HEADING_COLLAPSIBLE_BODY_MARKER)
                    && container
                        .attributes()
                        .get()
                        .contains_key(WIKIDOT_HEADING_COLLAPSIBLE_LINE_END_MARKER)
        ) && matches!(
            &elements[index],
            Element::Container(container)
                if container.ctype() == ContainerType::Span
                    && matches!(container.elements().first(), Some(Element::LineBreak))
        );
        if convert {
            let Element::Container(container) = elements.remove(index) else {
                unreachable!();
            };
            let mut children: Vec<Element<'t>> = (*container).into();
            children.remove(0);
            if matches!(children.first(), Some(Element::Text(text)) if text.starts_with('\n'))
            {
                let Some(Element::Text(text)) = children.first_mut() else {
                    unreachable!();
                };
                text.to_mut().remove(0);
                if text.is_empty() {
                    children.remove(0);
                }
            }
            elements.insert(
                index,
                Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    children,
                    AttributeMap::new(),
                ))),
            );
        }
        index += 1;
    }
}

fn unwrap_literal_continuation_paragraph<'t>(elements: &mut Vec<Element<'t>>) {
    if elements.len() < 2 {
        return;
    }
    let unwrap = matches!(
        (&elements[0], &elements[1]),
        (
            Element::Container(container),
            Element::Text(marker),
        ) if container.ctype() == ContainerType::Paragraph && marker.as_ref() == ">"
    );
    if !unwrap {
        return;
    }
    let Element::Container(container) = elements.remove(0) else {
        unreachable!();
    };
    let children: Vec<Element<'t>> = (*container).into();
    let count = children.len();
    elements.splice(0..0, children);
    elements.insert(count, Element::LineBreak);
}

fn wrap_text_before_collapsible<'t>(elements: &mut Vec<Element<'t>>) {
    let mut index = 1;
    while index < elements.len() {
        if matches!(elements[index], Element::Collapsible { .. })
            && elements.get(index - 1).is_some_and(inline_tail_element)
        {
            let mut start = index - 1;
            while start > 0 && inline_tail_element(&elements[start - 1]) {
                start -= 1;
            }
            let tail: Vec<Element<'t>> = elements.splice(start..index, []).collect();
            elements.insert(
                start,
                Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    tail,
                    AttributeMap::new(),
                ))),
            );
            index = start + 1;
        }
        index += 1;
    }
}

fn wrap_toc_tails<'t>(elements: &mut Vec<Element<'t>>) {
    let mut index = 0;
    while index + 1 < elements.len() {
        if matches!(elements[index], Element::TableOfContents { .. })
            && inline_tail_element(&elements[index + 1])
        {
            let mut end = index + 1;
            while end < elements.len() && inline_tail_element(&elements[end]) {
                end += 1;
            }
            let tail: Vec<Element<'t>> = elements.splice(index + 1..end, []).collect();
            elements.insert(
                index + 1,
                Element::Container(Box::new(Container::new(
                    ContainerType::Paragraph,
                    tail,
                    AttributeMap::new(),
                ))),
            );
        }
        index += 1;
    }
}

fn repair_footnote_shapes<'t>(
    root: &mut Vec<Element<'t>>,
    footnotes: &mut Vec<Vec<Element<'t>>>,
    has_footnote_block: &mut bool,
) {
    let mut external = Vec::new();
    for footnote in footnotes {
        nest_list_collapsible_body(footnote);
        external.extend(eject_heading_collapsible_tails(footnote));
        external.extend(eject_empty_collapsible_host_tail(footnote));
    }
    if external.is_empty() {
        return;
    }
    if let Some(index) = root
        .iter()
        .position(|element| matches!(element, Element::FootnoteBlock { .. }))
    {
        external.reverse();
        for element in external {
            root.insert(index + 1, element);
        }
    } else {
        root.push(Element::FootnoteBlock {
            title: None,
            hide: false,
            wikidot_wrappers: Box::new(Vec::new()),
            wikidot_inline_suffix: false,
            wikidot_inline_prefix: false,
            wikidot_tail_attached: false,
            wikidot_head_attached: false,
        });
        root.extend(external);
        *has_footnote_block = true;
    }
}

fn nest_list_collapsible_body<'t>(elements: &mut Vec<Element<'t>>) {
    let mut index = 0;
    while index + 1 < elements.len() {
        let move_body = matches!(
            &elements[index],
            Element::List { .. } if element_has_empty_collapsible_content(&elements[index])
        ) && elements[..index].iter().any(element_has_visible_text)
            && matches!(
                &elements[index + 1],
                Element::Container(container)
                    if container.ctype() == ContainerType::Paragraph
            );
        if move_body {
            let paragraph = elements.remove(index + 1);
            if !push_into_empty_collapsible_content(
                &mut elements[index],
                paragraph.clone(),
            ) {
                elements.insert(index + 1, paragraph);
            }
        }
        index += 1;
    }
}

fn eject_heading_collapsible_tails<'t>(
    elements: &mut Vec<Element<'t>>,
) -> Vec<Element<'t>> {
    let mut output = Vec::new();
    let mut index = 0;
    while index < elements.len() {
        let eject = matches!(
            &elements[index],
            Element::Container(container)
                if container.ctype() == ContainerType::Paragraph
                    && container
                        .attributes()
                        .get()
                        .contains_key(WIKIDOT_HEADING_COLLAPSIBLE_TAIL_MARKER)
        ) && elements[..index].iter().any(element_has_visible_text);
        if eject {
            let Element::Container(container) = elements.remove(index) else {
                unreachable!();
            };
            let children: Vec<Element<'t>> = (*container).into();
            output.extend(children);
        } else {
            index += 1;
        }
    }
    output
}

fn eject_empty_collapsible_host_tail<'t>(
    elements: &mut Vec<Element<'t>>,
) -> Vec<Element<'t>> {
    let mut output = Vec::new();
    let mut index = 0;
    while index + 1 < elements.len() {
        let has_host = matches!(
            &elements[index],
            Element::List { .. } if element_has_empty_collapsible_content(&elements[index])
        ) && elements[..index].iter().any(element_has_visible_text);
        if has_host {
            let mut tail = Vec::new();
            while index + 1 < elements.len() && inline_tail_element(&elements[index + 1])
            {
                tail.push(elements.remove(index + 1));
            }
            output.extend(tail);
        }
        index += 1;
    }
    output
}

fn element_has_visible_text(element: &Element<'_>) -> bool {
    match element {
        Element::Text(text) => !text.trim().is_empty(),
        Element::Container(container) => {
            container.elements().iter().any(element_has_visible_text)
        }
        Element::Anchor { elements, .. } => elements.iter().any(element_has_visible_text),
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            elements.iter().any(element_has_visible_text)
        }
        Element::Collapsible(collapsible) => {
            collapsible.elements.iter().any(element_has_visible_text)
        }
        Element::Include(include) => {
            include.elements.iter().any(element_has_visible_text)
        }
        Element::WikidotBlockFrame(frame) => {
            frame.children.iter().any(element_has_visible_text)
        }
        _ => false,
    }
}

fn element_has_empty_collapsible_content(element: &Element<'_>) -> bool {
    match element {
        Element::Collapsible(collapsible) => collapsible.elements.is_empty(),
        Element::WikidotBlockFrame(frame) => {
            let empty_content = frame
                .attributes
                .get()
                .get("class")
                .is_some_and(|class| class.as_ref() == "collapsible-block-content")
                && frame.children.is_empty();
            empty_content
                || frame
                    .children
                    .iter()
                    .any(element_has_empty_collapsible_content)
        }
        Element::Container(container) => container
            .elements()
            .iter()
            .any(element_has_empty_collapsible_content),
        Element::List { items, .. } => items.iter().any(|item| match item {
            ListItem::Elements { elements, .. } => {
                elements.iter().any(element_has_empty_collapsible_content)
            }
            ListItem::SubList { element } => {
                element_has_empty_collapsible_content(element)
            }
        }),
        _ => false,
    }
}

fn push_into_empty_collapsible_content<'t>(
    element: &mut Element<'t>,
    paragraph: Element<'t>,
) -> bool {
    match element {
        Element::WikidotBlockFrame(frame) => {
            let empty_content = frame
                .attributes
                .get()
                .get("class")
                .is_some_and(|class| class.as_ref() == "collapsible-block-content")
                && frame.children.is_empty();
            if empty_content {
                frame.children.push(paragraph);
                return true;
            }
            for child in &mut frame.children {
                if push_into_empty_collapsible_content(child, paragraph.clone()) {
                    return true;
                }
            }
            false
        }
        Element::Container(container) => {
            for child in container.elements_mut() {
                if push_into_empty_collapsible_content(child, paragraph.clone()) {
                    return true;
                }
            }
            false
        }
        Element::List { items, .. } => {
            for item in items.iter_mut() {
                let pushed = match item {
                    ListItem::Elements { elements, .. } => {
                        elements.iter_mut().any(|element| {
                            push_into_empty_collapsible_content(
                                element,
                                paragraph.clone(),
                            )
                        })
                    }
                    ListItem::SubList { element } => {
                        push_into_empty_collapsible_content(element, paragraph.clone())
                    }
                };
                if pushed {
                    return true;
                }
            }
            false
        }
        _ => false,
    }
}

#[cfg(all(test, feature = "html"))]
mod tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    fn render_wikidot(raw_source: &str) -> String {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = raw_source.to_owned();
        crate::preprocess_for_layout(&mut source, settings.layout);
        let tokenization = crate::tokenize(&source);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    #[test]
    fn heading_collapsible_list_followers_do_not_leak_heading_span() {
        let bullet = render_wikidot("+ [[collapsible]]x[[/collapsible]]\n* i");
        assert!(
            bullet.ends_with("<p><span>x</span></p><ul>\n<li>i</li>\n</ul>"),
            "{bullet}"
        );

        let ordered = render_wikidot("+ [[collapsible]]x[[/collapsible]]\n# i");
        assert!(
            ordered.ends_with("<p><span>x</span></p><ol>\n<li>i</li>\n</ol>"),
            "{ordered}"
        );

        let multi = render_wikidot("+ [[collapsible]]x[[/collapsible]]\n* i\n* j");
        assert!(
            multi.ends_with("<p><span>x</span></p><ul>\n<li>i</li>\n<li>j</li>\n</ul>"),
            "{multi}"
        );

        let explicit_span =
            render_wikidot("+ [[collapsible]]x[[/collapsible]]\n* [[span]]i[[/span]]");
        assert!(
            explicit_span
                .ends_with("<p><span>x</span></p><ul>\n<li><span>i</span></li>\n</ul>"),
            "{explicit_span}"
        );
    }

    #[test]
    fn quoted_prefixed_collapsible_keeps_inline_body_inside_content() {
        let html = render_wikidot("> lead [[collapsible]]x[[/collapsible]] tail");
        assert!(
            html.contains("<div class=\"collapsible-block-content\"><p>x</p></div>"),
            "{html}",
        );
        assert!(
            html.ends_with("</div></div></div>\ntail</blockquote>"),
            "{html}",
        );
    }

    #[test]
    fn heading_collapsible_blank_line_follower_wraps_without_leading_break() {
        let empty_heading = render_wikidot("+ [[collapsible]][[/collapsible]]\n\nAFTER");
        assert!(
            empty_heading.ends_with("</div></div></div><p><span>AFTER</span></p>"),
            "{empty_heading}",
        );

        let bottom_hide = render_wikidot(
            "+ [[collapsible hideLocation=\"bottom\"]]x[[/collapsible]]\n\nAFTER",
        );
        assert!(bottom_hide.ends_with("</div><p>AFTER</p>"), "{bottom_hide}",);
    }
}

#[cfg(test)]
mod targeted_collapsible_placement_tests {
    use super::*;
    use crate::data::PageRef;
    use crate::tree::{
        CollapsibleElement, Element, IncludeElement, ListItem, ListType,
        WikidotBlockFrameElement,
    };

    fn paragraph(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            elements,
            AttributeMap::new(),
        )))
    }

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

    fn collapsible(elements: Vec<Element<'static>>) -> Element<'static> {
        Element::Collapsible(Box::new(CollapsibleElement {
            elements,
            unfolded_tail_start: None,
            wikidot_label_spans: Vec::new(),
            wikidot_bottom_label_spans: None,
            wikidot_block_open_elements: Vec::new(),
            attributes: AttributeMap::new(),
            start_open: false,
            show_text: None,
            hide_text: None,
            show_top: true,
            show_bottom: true,
        }))
    }

    fn frame(
        attributes: AttributeMap<'static>,
        children: Vec<Element<'static>>,
    ) -> Element<'static> {
        Element::WikidotBlockFrame(Box::new(WikidotBlockFrameElement {
            attributes,
            children,
            collapsible_link: None,
            omit_close: false,
            outer_close_eof: false,
        }))
    }

    #[test]
    fn repair_swapped_walk_descends_into_color_children() {
        let mut colored = Element::Color(Box::new(ColorElement {
            color: cow!("red"),
            background: false,
            elements: vec![collapsible(vec![paragraph(vec![Element::Text(cow!("x"))])])],
            attributes: AttributeMap::new(),
        }));
        let mut region = 0;
        repair_swapped_walk_into(&mut colored, &[false], &mut region);
        assert_eq!(region, 1);
    }

    #[test]
    fn collapsible_placement_vector_helpers_cover_shape_branches() {
        let mut elements = vec![list(vec![ListItem::Elements {
            elements: Box::new(vec![collapsible(vec![paragraph(vec![Element::Text(
                cow!("tail"),
            )])])]),
            attributes: AttributeMap::new(),
        }])];
        relocate_empty_collapsible_list_tail(&mut elements);
        assert_eq!(elements.len(), 2);
        relocate_empty_collapsible_list_tail(&mut Vec::new());

        let lead = Element::Text(cow!("lead "));
        let mut elements = vec![
            lead,
            collapsible(Vec::new()),
            Element::Text(cow!("body")),
            Element::Text(cow!("next")),
        ];
        restore_quoted_collapsible_bodies(&mut elements);
        assert_eq!(elements.len(), 3);
        let mut elements = vec![
            Element::Text(cow!("lead")),
            collapsible(vec![Element::Text(cow!("old"))]),
            Element::Text(cow!("\n")),
            Element::Text(cow!("new")),
        ];
        restore_quoted_collapsible_bodies(&mut elements);
        let mut elements = vec![
            Element::Text(cow!("lead")),
            collapsible(vec![Element::Text(cow!("old"))]),
            Element::Text(cow!("next")),
        ];
        restore_quoted_collapsible_bodies(&mut elements);

        let mut attrs = AttributeMap::new();
        attrs.insert_raw(
            cow!(crate::tree::WIKIDOT_HEADING_COLLAPSIBLE_TAIL_MARKER),
            cow!(""),
        );
        let mut elements = vec![Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::Text(cow!("tail"))],
            attrs,
        )))];
        unwrap_heading_tail_paragraphs(&mut elements);
        assert_eq!(elements.len(), 1);
        unwrap_heading_tail_paragraphs(&mut Vec::new());

        let mut elements = vec![
            collapsible(Vec::new()),
            Element::Container(Box::new(Container::new(
                ContainerType::Span,
                vec![Element::LineBreak, Element::Text(cow!("\nrest"))],
                AttributeMap::new(),
            ))),
            collapsible(Vec::new()),
            Element::Container(Box::new(Container::new(
                ContainerType::Span,
                vec![Element::LineBreak, Element::Text(cow!("\n"))],
                AttributeMap::new(),
            ))),
        ];
        paragraph_heading_collapsible_continuation(&mut elements);
        assert_eq!(elements.len(), 4);
        paragraph_heading_collapsible_continuation(&mut Vec::new());

        let mut attrs = AttributeMap::new();
        attrs.insert_raw(
            cow!(crate::tree::WIKIDOT_HEADING_COLLAPSIBLE_BODY_MARKER),
            cow!(""),
        );
        attrs.insert_raw(
            cow!(crate::tree::WIKIDOT_HEADING_COLLAPSIBLE_LINE_END_MARKER),
            cow!(""),
        );
        let body_owner = Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            Vec::new(),
            attrs,
        )));
        let mut elements = vec![
            body_owner.clone(),
            Element::Container(Box::new(Container::new(
                ContainerType::Span,
                vec![Element::LineBreak, Element::Text(cow!("\nrest"))],
                AttributeMap::new(),
            ))),
            body_owner,
            Element::Container(Box::new(Container::new(
                ContainerType::Span,
                vec![Element::LineBreak, Element::Text(cow!("\n"))],
                AttributeMap::new(),
            ))),
        ];
        paragraph_heading_body_continuation(&mut elements);
        assert_eq!(elements.len(), 4);
        paragraph_heading_body_continuation(&mut Vec::new());

        let mut elements = vec![
            paragraph(vec![Element::Text(cow!("a"))]),
            Element::Text(cow!(">")),
        ];
        unwrap_literal_continuation_paragraph(&mut elements);
        assert!(elements.iter().any(|e| matches!(e, Element::LineBreak)));
        unwrap_literal_continuation_paragraph(&mut vec![Element::Text(cow!(">"))]);
        unwrap_literal_continuation_paragraph(&mut vec![
            Element::Text(cow!("a")),
            Element::Text(cow!(">")),
        ]);

        let mut elements = vec![
            Element::Text(cow!("a")),
            Element::Text(cow!("b")),
            collapsible(Vec::new()),
        ];
        wrap_text_before_collapsible(&mut elements);
        assert_eq!(elements.len(), 2);

        let toc = Element::TableOfContents {
            align: None,
            attributes: AttributeMap::new(),
            wikidot_label_spans: Box::new(Vec::new()),
        };
        let mut elements = Vec::new();
        insert_break_after_root_toc(&mut elements);
        let mut elements = vec![toc.clone(), Element::LineBreak];
        insert_break_after_root_toc(&mut elements);
        let mut elements = vec![toc, Element::Text(cow!("x"))];
        insert_break_after_root_toc(&mut elements);
        assert!(matches!(elements[1], Element::LineBreak));
    }

    #[test]
    fn collapsible_source_and_visibility_helpers_cover_edges() {
        assert!(source_has_nonempty_heading_collapsible(
            "++ [[collapsible]] body [[/collapsible]]"
        ));
        assert!(!source_has_nonempty_heading_collapsible(
            "+ [[collapsiblex]]"
        ));
        assert!(!source_has_nonempty_heading_collapsible(
            "+ [[collapsible]]"
        ));
        assert_eq!(empty_collapsible_tail("plain"), None);
        assert_eq!(empty_collapsible_tail("[[collapsible ]]rest"), None);
        assert_eq!(
            empty_collapsible_tail("[[collapsible]][[/collapsible]]rest"),
            Some("rest")
        );
        assert!(source_has_quote_list_empty_collapsible_tail(
            "> * [[collapsible]][[/collapsible]]x"
        ));
        assert!(!source_has_quote_list_empty_collapsible_tail("> x"));
        assert!(source_has_literal_quote_collapsible_continuation(
            "> text\n> > [[collapsible]][[/collapsible]]x"
        ));
        assert!(!source_has_literal_quote_collapsible_continuation("> x"));

        let visible = Element::Text(cow!("x"));
        let invisible = Element::Text(cow!("   "));
        assert!(element_has_visible_text(&visible));
        assert!(!element_has_visible_text(&invisible));
        assert!(element_has_visible_text(&paragraph(vec![visible.clone()])));
        assert!(element_has_visible_text(&Element::Anchor {
            elements: Box::new(vec![visible.clone()]),
            attributes: AttributeMap::new(),
            target: None,
        }));
        assert!(element_has_visible_text(&Element::Color(Box::new(
            ColorElement {
                color: cow!("red"),
                background: false,
                elements: vec![visible.clone()],
                attributes: AttributeMap::new(),
            }
        ))));
        assert!(element_has_visible_text(&collapsible(vec![
            visible.clone()
        ])));
        assert!(element_has_visible_text(&Element::Include(Box::new(
            IncludeElement {
                paragraph_safe: true,
                variables: crate::tree::VariableMap::new(),
                location: PageRef::page_only("x"),
                elements: vec![visible.clone()],
            }
        ))));
        assert!(element_has_visible_text(&frame(
            AttributeMap::new(),
            vec![visible],
        )));
        assert!(!element_has_visible_text(&Element::LineBreak));
    }

    #[test]
    fn collapsible_frame_push_and_quote_recursion_cover_children() {
        let mut class_attrs = AttributeMap::new();
        class_attrs.insert("class", cow!("collapsible-block-content"));
        let mut empty_frame = frame(class_attrs.clone(), Vec::new());
        assert!(push_into_empty_collapsible_content(
            &mut empty_frame,
            paragraph(Vec::new()),
        ));
        let nested_frame = frame(class_attrs.clone(), Vec::new());
        let mut outer_frame = frame(AttributeMap::new(), vec![nested_frame]);
        assert!(push_into_empty_collapsible_content(
            &mut outer_frame,
            paragraph(Vec::new()),
        ));
        let mut container = paragraph(vec![frame(class_attrs.clone(), Vec::new())]);
        assert!(push_into_empty_collapsible_content(
            &mut container,
            paragraph(Vec::new()),
        ));
        let mut list_element = list(vec![ListItem::Elements {
            elements: Box::new(vec![frame(class_attrs.clone(), Vec::new())]),
            attributes: AttributeMap::new(),
        }]);
        assert!(push_into_empty_collapsible_content(
            &mut list_element,
            paragraph(Vec::new()),
        ));
        let mut sublist = list(vec![ListItem::SubList {
            element: Box::new(frame(class_attrs, Vec::new())),
        }]);
        assert!(push_into_empty_collapsible_content(
            &mut sublist,
            paragraph(Vec::new()),
        ));
        let mut no_content = frame(AttributeMap::new(), Vec::new());
        assert!(!push_into_empty_collapsible_content(
            &mut no_content,
            paragraph(Vec::new()),
        ));
        let mut container_no_content = paragraph(Vec::new());
        assert!(!push_into_empty_collapsible_content(
            &mut container_no_content,
            paragraph(Vec::new()),
        ));

        let flags = QuoteRepairFlags {
            empty_list_tail: false,
            nonempty_collapsible_tail: false,
            text_then_collapsible: false,
            literal_continuation: false,
        };
        let mut elements = vec![Element::Include(Box::new(IncludeElement {
            paragraph_safe: true,
            variables: crate::tree::VariableMap::new(),
            location: PageRef::page_only("x"),
            elements: vec![Element::Text(cow!("x"))],
        }))];
        repair_quote_elements_inner(&mut elements, true, flags);
    }
    #[test]
    fn targeted_collapsible_remaining_helpers_cover_nested_children() {
        let mut elements = vec![Element::Include(Box::new(IncludeElement {
            paragraph_safe: true,
            variables: crate::tree::VariableMap::new(),
            location: PageRef::page_only("x"),
            elements: vec![Element::Text(cow!("x"))],
        }))];
        visit_elements_mut(&mut elements, |_| {});

        let mut class_attrs = AttributeMap::new();
        class_attrs.insert("class", cow!("collapsible-block-content"));
        let align = Element::Container(Box::new(Container::new(
            ContainerType::Align(crate::tree::Alignment::Center),
            vec![Element::Text(cow!("a"))],
            AttributeMap::new(),
        )));
        let mut elements = vec![
            frame(class_attrs.clone(), Vec::new()),
            align,
            Element::Include(Box::new(IncludeElement {
                paragraph_safe: true,
                variables: crate::tree::VariableMap::new(),
                location: PageRef::page_only("x"),
                elements: vec![frame(class_attrs.clone(), Vec::new())],
            })),
            Element::DefinitionList(vec![crate::tree::DefinitionListItem {
                key_string: cow!("k"),
                key_elements: vec![Element::Text(cow!("k"))],
                value_elements: vec![frame(class_attrs, Vec::new())],
            }]),
            Element::TabView(vec![crate::tree::TabViewItem::Content(vec![
                Element::Text(cow!("tab")),
            ])]),
        ];
        let mut region = 0;
        repair_swapped_walk(&mut elements, &[true, false], &mut region);
        assert!(elements.iter().any(|e| matches!(e, Element::LineBreak)));

        let inner = Element::List {
            ltype: crate::tree::ListType::Bullet,
            items: Box::new(vec![ListItem::Elements {
                elements: Box::new(vec![Element::Container(Box::new(Container::new(
                    ContainerType::Span,
                    vec![Element::Text(cow!("x"))],
                    AttributeMap::new(),
                )))]),
                attributes: AttributeMap::new(),
            }]),
            attributes: AttributeMap::new(),
            wikidot_explicit_block: false,
            wikidot_marker_head_spawn: false,
            wikidot_unclosed: false,
        };
        let mut items = vec![ListItem::SubList {
            element: Box::new(inner),
        }];
        unwrap_leaked_heading_span_in_list_items(&mut items);

        let existing = list(Vec::new());
        let mut elements = vec![existing, Element::Text(cow!("x"))];
        retain_cross_line_empty_div_list(&mut elements, "x");
        assert_eq!(elements.len(), 2);

        let flags = QuoteRepairFlags {
            empty_list_tail: true,
            nonempty_collapsible_tail: false,
            text_then_collapsible: false,
            literal_continuation: true,
        };
        let mut elements = vec![
            list(vec![ListItem::Elements {
                elements: Box::new(vec![collapsible(vec![paragraph(vec![
                    Element::Text(cow!("tail")),
                ])])]),
                attributes: AttributeMap::new(),
            }]),
            paragraph(vec![Element::Text(cow!("a"))]),
            Element::Text(cow!(">")),
        ];
        repair_quote_vector(&mut elements, flags);

        let mut elements = vec![Element::Include(Box::new(IncludeElement {
            paragraph_safe: true,
            variables: crate::tree::VariableMap::new(),
            location: PageRef::page_only("x"),
            elements: vec![Element::Text(cow!("x"))],
        }))];
        let flags = QuoteRepairFlags {
            empty_list_tail: false,
            nonempty_collapsible_tail: false,
            text_then_collapsible: true,
            literal_continuation: false,
        };
        repair_quote_elements_inner(&mut elements, false, flags);

        let mut include = Element::Include(Box::new(IncludeElement {
            paragraph_safe: true,
            variables: crate::tree::VariableMap::new(),
            location: PageRef::page_only("x"),
            elements: vec![collapsible(Vec::new())],
        }));
        let mut region = 0;
        repair_swapped_walk_into(&mut include, &[true], &mut region);

        let mut container = Element::Container(Box::new(Container::new(
            ContainerType::Paragraph,
            vec![Element::Text(cow!("x"))],
            AttributeMap::new(),
        )));
        let _ =
            push_into_empty_collapsible_content(&mut container, paragraph(Vec::new()));
    }
}

#[cfg(all(test, feature = "html"))]
mod targeted_collapsible_extra_tests {
    use super::*;
    use crate::data::PageRef;
    use crate::tree::{
        AttributeMap, Container, ContainerType, Element, IncludeElement, ListItem,
        ListType,
    };

    fn test_list(items: Vec<ListItem<'static>>) -> Element<'static> {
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
    fn collapsible_helpers_cover_sub_lists_and_existing_div_list() {
        let mut region = 0;
        let list_element = test_list(vec![
            ListItem::Elements {
                elements: Box::new(vec![Element::Text(cow!("x"))]),
                attributes: AttributeMap::new(),
            },
            ListItem::SubList {
                element: Box::new(Element::Text(cow!("sub"))),
            },
        ]);
        let mut elements = vec![list_element];
        repair_swapped_walk(&mut elements, &[], &mut region);

        let span_item = ListItem::Elements {
            elements: Box::new(vec![Element::Container(Box::new(Container::new(
                ContainerType::Span,
                vec![Element::Text(cow!("x"))],
                AttributeMap::new(),
            )))]),
            attributes: AttributeMap::new(),
        };
        let plain_item = ListItem::Elements {
            elements: Box::new(vec![Element::Text(cow!("plain"))]),
            attributes: AttributeMap::new(),
        };
        let non_list_sub = ListItem::SubList {
            element: Box::new(Element::Text(cow!("not list"))),
        };
        let inner_list = test_list(vec![span_item, plain_item]);
        let mut items = vec![
            ListItem::Elements {
                elements: Box::new(vec![Element::Text(cow!("head"))]),
                attributes: AttributeMap::new(),
            },
            ListItem::SubList {
                element: Box::new(inner_list),
            },
            non_list_sub,
        ];
        unwrap_leaked_heading_span_in_list_items(&mut items);

        let mut elements = vec![test_list(Vec::new()), Element::Text(cow!("x"))];
        retain_cross_line_empty_div_list(&mut elements, "* [[div]]\n[[/div]]");
        assert_eq!(elements.len(), 2);

        let mut include = Element::Include(Box::new(IncludeElement {
            paragraph_safe: true,
            variables: crate::tree::VariableMap::new(),
            location: PageRef::page_only("x"),
            elements: vec![Element::Collapsible(Box::new(
                crate::tree::CollapsibleElement {
                    elements: Vec::new(),
                    unfolded_tail_start: None,
                    wikidot_label_spans: Vec::new(),
                    wikidot_bottom_label_spans: None,
                    wikidot_block_open_elements: Vec::new(),
                    attributes: AttributeMap::new(),
                    start_open: false,
                    show_text: None,
                    hide_text: None,
                    show_top: true,
                    show_bottom: true,
                },
            ))],
        }));
        let mut region = 0;
        repair_swapped_walk_into(&mut include, &[], &mut region);
    }
}
