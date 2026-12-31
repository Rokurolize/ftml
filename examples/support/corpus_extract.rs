/*
 * examples/support/corpus_extract.rs
 *
 * ftml - Library to parse Wikidot text
 * Copyright (C) 2019-2026 Wikijump Team
 */

use ftml::tree::{
    ColorElement, ContainerType, DefinitionListItem, Element, LinkLabel, LinkLocation,
    ListItem, PartialElement, TabViewItem,
};
use serde::Serialize;

pub const CREDIT_START_SENTINEL: &str = "\u{E010}FTML_CREDIT_START\u{E010}";
pub const CREDIT_END_SENTINEL: &str = "\u{E011}FTML_CREDIT_END\u{E011}";
const MAX_LEADING_BOLD_CHARS: usize = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreditMarker {
    Start,
    End,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct StructuredBlock {
    pub kind: &'static str,
    pub depth: usize,
    pub title_or_label: Option<String>,
    pub leading_bold: Option<String>,
    pub text: String,
}

pub fn classify_credit_marker(target_page: &str) -> Option<CreditMarker> {
    let lower = target_page.trim().to_ascii_lowercase();
    match lower.as_str() {
        "credit:start" | "credit:start-standalone" | "info:start" => {
            Some(CreditMarker::Start)
        }
        "credit:end" | "credit:end-standalone" | "info:end" => Some(CreditMarker::End),
        _ => None,
    }
}

pub fn extract_credit_blocks(expanded: &str) -> (String, Vec<String>) {
    let mut cleaned = String::with_capacity(expanded.len());
    let mut credit_blocks = Vec::new();
    let mut cursor = 0usize;

    while let Some(rel_start) = expanded[cursor..].find(CREDIT_START_SENTINEL) {
        let start = cursor + rel_start;
        cleaned.push_str(&expanded[cursor..start]);
        let after_start = start + CREDIT_START_SENTINEL.len();
        if let Some(rel_end) = expanded[after_start..].find(CREDIT_END_SENTINEL) {
            let end = after_start + rel_end;
            let raw_credit = expanded[after_start..end]
                .replace(CREDIT_START_SENTINEL, "")
                .replace(CREDIT_END_SENTINEL, "");
            let trimmed = raw_credit.trim();
            if !trimmed.is_empty() {
                credit_blocks.push(trimmed.to_owned());
            }
            cleaned.push('\n');
            cursor = end + CREDIT_END_SENTINEL.len();
        } else {
            cursor = after_start;
        }
    }

    cleaned.push_str(&expanded[cursor..]);
    if cleaned.contains(CREDIT_END_SENTINEL) {
        cleaned = cleaned.replace(CREDIT_END_SENTINEL, "");
    }
    (cleaned, credit_blocks)
}

pub fn explicit_link_label(label: &LinkLabel<'_>) -> Option<String> {
    match label {
        LinkLabel::Text(text) | LinkLabel::TextPreservingNul(text) => {
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
        LinkLabel::Slug(_) | LinkLabel::Title(_) | LinkLabel::Url | LinkLabel::Page => {
            None
        }
    }
}

pub fn relative_url_target_page(url: &str) -> Option<(Option<String>, String)> {
    if url.starts_with('/') && !url.starts_with("//") && !url.starts_with("/local--") {
        let without_slash = url.trim_start_matches('/');
        let path_only = without_slash
            .split(['#', '?'])
            .next()
            .unwrap_or("")
            .trim_end_matches('/');
        if !path_only.is_empty() && !path_only.contains('/') {
            return Some((None, path_only.to_ascii_lowercase()));
        }
        return None;
    }
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let (host, path) = rest.split_once('/')?;
    let host_lower = host.to_ascii_lowercase();
    let site = host_lower.strip_suffix(".wikidot.com")?;
    if site.is_empty() || site.contains('.') {
        return None;
    }
    let path_only = path
        .split(['#', '?'])
        .next()
        .unwrap_or("")
        .trim_end_matches('/');
    if path_only.is_empty() || path_only.contains('/') || path_only.starts_with("local--")
    {
        return None;
    }
    Some((Some(site.to_owned()), path_only.to_ascii_lowercase()))
}

fn push_newline(buf: &mut String) {
    if !buf.is_empty() && !buf.ends_with('\n') {
        buf.push('\n');
    }
}

fn render_link_prose(link: &LinkLocation<'_>, label: &LinkLabel<'_>, out: &mut String) {
    match label {
        LinkLabel::Text(text)
        | LinkLabel::TextPreservingNul(text)
        | LinkLabel::Slug(text)
        | LinkLabel::Title(text) => out.push_str(text),
        LinkLabel::Page => {
            if let LinkLocation::Page(page_ref) = link {
                out.push_str(page_ref.page());
            }
        }
        LinkLabel::Url => {
            if let LinkLocation::Url(url) = link {
                out.push_str(url);
            }
        }
    }
}

fn collect_prose_elements(elements: &[Element<'_>], out: &mut String) {
    for element in elements {
        collect_prose_element(element, out);
    }
}

fn collect_prose_element(element: &Element<'_>, out: &mut String) {
    match element {
        Element::Container(container) => match container.ctype() {
            ContainerType::Hidden => {}
            ContainerType::RubyText => {
                out.push('(');
                collect_prose_elements(container.elements(), out);
                out.push(')');
            }
            ContainerType::Div
            | ContainerType::Paragraph
            | ContainerType::Blockquote
            | ContainerType::Header(_) => {
                push_newline(out);
                collect_prose_elements(container.elements(), out);
                push_newline(out);
            }
            _ => collect_prose_elements(container.elements(), out),
        },
        Element::Text(text)
        | Element::LiteralText(text)
        | Element::Raw(text)
        | Element::AngleRaw(text)
        | Element::Form(text) => out.push_str(text),
        Element::Email(email) => out.push_str(email),
        Element::EmailDescribed { label, .. } => out.push_str(label),
        Element::StandaloneButton(button) => out.push_str(&button.label),
        Element::Anchor { elements, .. } => {
            collect_prose_elements(elements, out);
        }
        Element::Color(color) => {
            let ColorElement { elements, .. } = color.as_ref();
            collect_prose_elements(elements, out);
        }
        Element::Link { link, label, .. } => render_link_prose(link, label, out),
        Element::FileLink { label, .. } => out.push_str(label),
        Element::User { name, .. } => out.push_str(name),
        Element::Collapsible(collapsible) => {
            push_newline(out);
            collect_prose_elements(&collapsible.elements, out);
            push_newline(out);
        }
        Element::WikidotBlockFrame(frame) => {
            push_newline(out);
            collect_prose_elements(&frame.children, out);
            push_newline(out);
        }
        Element::TabView(items) => {
            for item in items {
                match item {
                    TabViewItem::Tab(tab) | TabViewItem::Remote(tab) => {
                        push_newline(out);
                        out.push_str(&tab.label);
                        push_newline(out);
                        collect_prose_elements(&tab.elements, out);
                        push_newline(out);
                    }
                    TabViewItem::Content(elems) => {
                        push_newline(out);
                        collect_prose_elements(elems, out);
                        push_newline(out);
                    }
                }
            }
        }
        Element::Table(table) => {
            push_newline(out);
            for row in &table.rows {
                for (idx, cell) in row.cells.iter().enumerate() {
                    if idx > 0 {
                        out.push(' ');
                    }
                    collect_prose_elements(&cell.elements, out);
                }
                push_newline(out);
            }
        }
        Element::List { items, .. } => {
            push_newline(out);
            for item in items.iter() {
                match item {
                    ListItem::SubList { element } => {
                        collect_prose_element(element.as_ref(), out)
                    }
                    ListItem::Elements { elements, .. } => {
                        if !elements.is_empty() {
                            collect_prose_elements(elements, out);
                            push_newline(out);
                        }
                    }
                }
            }
        }
        Element::DefinitionList(items) => {
            push_newline(out);
            for DefinitionListItem {
                key_elements,
                value_elements,
                ..
            } in items
            {
                collect_prose_elements(key_elements, out);
                out.push(' ');
                collect_prose_elements(value_elements, out);
                push_newline(out);
            }
        }
        Element::Include(include) => collect_prose_elements(&include.elements, out),
        Element::LineBreak | Element::LineBreaks(_) => push_newline(out),
        Element::Partial(partial) => match partial {
            PartialElement::ListItem(ListItem::Elements { elements, .. }) => {
                collect_prose_elements(elements, out);
                push_newline(out);
            }
            PartialElement::ListItem(ListItem::SubList { element }) => {
                collect_prose_element(element, out);
            }
            PartialElement::TableRow(row) => {
                for (idx, cell) in row.cells.iter().enumerate() {
                    if idx > 0 {
                        out.push(' ');
                    }
                    collect_prose_elements(&cell.elements, out);
                }
                push_newline(out);
            }
            PartialElement::TableCell(cell) => {
                collect_prose_elements(&cell.elements, out);
            }
            PartialElement::WikidotFoster(elems)
            | PartialElement::WikidotCollapsibleTail(elems) => {
                collect_prose_elements(elems, out);
            }
            PartialElement::Tab(tab) => {
                push_newline(out);
                out.push_str(&tab.label);
                push_newline(out);
                collect_prose_elements(&tab.elements, out);
                push_newline(out);
            }
            PartialElement::RubyText(ruby) => {
                out.push('(');
                collect_prose_elements(&ruby.elements, out);
                out.push(')');
            }
            _ => {}
        },
        Element::Code(_)
        | Element::Style(_)
        | Element::Html { .. }
        | Element::Iframe { .. }
        | Element::Embed(_)
        | Element::EmbedVideo(_)
        | Element::Module(_)
        | Element::Math(_)
        | Element::MathInline { .. }
        | Element::EquationReference(_)
        | Element::Image(_)
        | Element::Audio { .. }
        | Element::Video { .. }
        | Element::Gallery(_)
        | Element::SocialButtons(_)
        | Element::RadioButton { .. }
        | Element::CheckBox { .. }
        | Element::TableOfContents { .. }
        | Element::Footnote(_)
        | Element::FootnoteBlock { .. }
        | Element::BibliographyCite { .. }
        | Element::BibliographyBlock { .. }
        | Element::AnchorName(_)
        | Element::ClearFloat(_)
        | Element::HorizontalRule
        | Element::ContentSeparator
        | Element::Variable(_)
        | Element::Date { .. }
        | Element::Delayed(_) => {}
    }
}

pub fn render_prose(elements: &[Element<'_>]) -> String {
    let mut out = String::new();
    collect_prose_elements(elements, &mut out);
    out.trim().to_owned()
}

pub fn extract_leading_bold<'a, I>(elements: I) -> Option<String>
where
    I: IntoIterator<Item = &'a Element<'a>>,
{
    for element in elements {
        match element {
            Element::Text(t) | Element::Raw(t) if t.trim().is_empty() => continue,
            Element::LineBreak
            | Element::LineBreaks(_)
            | Element::AnchorName(_)
            | Element::Style(_)
            | Element::Module(_) => continue,
            Element::Container(c) if c.ctype() == ContainerType::Bold => {
                let text = render_prose(c.elements());
                if !text.is_empty() && text.chars().count() <= MAX_LEADING_BOLD_CHARS {
                    return Some(text);
                }
                return None;
            }
            Element::Container(c)
                if matches!(
                    c.ctype(),
                    ContainerType::Span
                        | ContainerType::Align(_)
                        | ContainerType::Size
                        | ContainerType::Italics
                ) =>
            {
                return extract_leading_bold(c.elements());
            }
            Element::Color(color) => {
                let ColorElement { elements, .. } = color.as_ref();
                return extract_leading_bold(elements);
            }
            _ => return None,
        }
    }
    None
}

fn has_block_descendant(elements: &[Element<'_>]) -> bool {
    elements.iter().any(|el| match el {
        Element::Container(c) => {
            matches!(
                c.ctype(),
                ContainerType::Header(_)
                    | ContainerType::Paragraph
                    | ContainerType::Blockquote
                    | ContainerType::Div
                    | ContainerType::Note
            ) || has_block_descendant(c.elements())
        }
        Element::Collapsible(_)
        | Element::TabView(_)
        | Element::Table(_)
        | Element::List { .. }
        | Element::DefinitionList(_)
        | Element::WikidotBlockFrame(_) => true,
        _ => false,
    })
}

fn emit_blockquote_segments(
    elements: &[Element<'_>],
    quote_depth: usize,
    out: &mut Vec<StructuredBlock>,
) {
    let mut segment: Vec<&Element<'_>> = Vec::new();
    let flush = |seg: &mut Vec<&Element<'_>>, blocks: &mut Vec<StructuredBlock>| {
        if seg.is_empty() {
            return;
        }
        let mut text = String::new();
        for el in seg.iter() {
            collect_prose_element(el, &mut text);
        }
        let trimmed = text.trim().to_owned();
        if !trimmed.is_empty() {
            let leading_bold = extract_leading_bold(seg.iter().copied());
            blocks.push(StructuredBlock {
                kind: "blockquote",
                depth: quote_depth,
                title_or_label: None,
                leading_bold,
                text: trimmed,
            });
        }
        seg.clear();
    };

    for (idx, element) in elements.iter().enumerate() {
        if matches!(element, Element::LineBreak | Element::LineBreaks(_)) {
            let next_starts_bold = elements
                .get(idx + 1..)
                .and_then(extract_leading_bold)
                .is_some();
            if next_starts_bold {
                flush(&mut segment, out);
                continue;
            }
        }
        segment.push(element);
    }
    flush(&mut segment, out);
}

pub fn extract_blocks(
    elements: &[Element<'_>],
    depth: usize,
    quote_depth: usize,
    out: &mut Vec<StructuredBlock>,
) {
    let mut loose: Vec<&Element<'_>> = Vec::new();
    let flush_loose = |buf: &mut Vec<&Element<'_>>, blocks: &mut Vec<StructuredBlock>| {
        if buf.is_empty() {
            return;
        }
        let mut text = String::new();
        for el in buf.iter() {
            collect_prose_element(el, &mut text);
        }
        let trimmed = text.trim().to_owned();
        if !trimmed.is_empty() {
            let leading_bold = extract_leading_bold(buf.iter().copied());
            let (kind, eff_depth) = if quote_depth > 0 {
                ("blockquote", quote_depth)
            } else {
                ("paragraph", depth)
            };
            blocks.push(StructuredBlock {
                kind,
                depth: eff_depth,
                title_or_label: None,
                leading_bold,
                text: trimmed,
            });
        }
        buf.clear();
    };

    for element in elements {
        match element {
            Element::Container(container) => match container.ctype() {
                ContainerType::Hidden => {}
                ContainerType::Header(heading) => {
                    flush_loose(&mut loose, out);
                    let text = render_prose(container.elements());
                    if !text.is_empty() {
                        out.push(StructuredBlock {
                            kind: "heading",
                            depth: usize::from(heading.level.value()),
                            title_or_label: None,
                            leading_bold: extract_leading_bold(container.elements()),
                            text,
                        });
                    }
                }
                ContainerType::Paragraph => {
                    flush_loose(&mut loose, out);
                    if quote_depth > 0 {
                        emit_blockquote_segments(container.elements(), quote_depth, out);
                    } else {
                        let text = render_prose(container.elements());
                        if !text.is_empty() {
                            out.push(StructuredBlock {
                                kind: "paragraph",
                                depth,
                                title_or_label: None,
                                leading_bold: extract_leading_bold(container.elements()),
                                text,
                            });
                        }
                    }
                }
                ContainerType::Blockquote => {
                    flush_loose(&mut loose, out);
                    extract_blocks(container.elements(), depth, quote_depth + 1, out);
                }
                ContainerType::Div | ContainerType::Note => {
                    flush_loose(&mut loose, out);
                    extract_blocks(container.elements(), depth, quote_depth, out);
                }
                _ if has_block_descendant(container.elements()) => {
                    flush_loose(&mut loose, out);
                    extract_blocks(container.elements(), depth, quote_depth, out);
                }
                _ => loose.push(element),
            },
            Element::Collapsible(collapsible) => {
                flush_loose(&mut loose, out);
                let title = collapsible
                    .show_text
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                if has_block_descendant(&collapsible.elements) {
                    out.push(StructuredBlock {
                        kind: "collapsible",
                        depth,
                        title_or_label: title,
                        leading_bold: None,
                        text: String::new(),
                    });
                    extract_blocks(&collapsible.elements, depth + 1, quote_depth, out);
                } else {
                    let text = render_prose(&collapsible.elements);
                    if title.is_some() || !text.is_empty() {
                        out.push(StructuredBlock {
                            kind: "collapsible",
                            depth,
                            title_or_label: title,
                            leading_bold: extract_leading_bold(&collapsible.elements),
                            text,
                        });
                    }
                }
            }
            Element::TabView(tabs) => {
                flush_loose(&mut loose, out);
                for tab in tabs {
                    match tab {
                        TabViewItem::Tab(t) | TabViewItem::Remote(t) => {
                            let label = {
                                let trimmed = t.label.trim();
                                (!trimmed.is_empty()).then(|| trimmed.to_owned())
                            };
                            if has_block_descendant(&t.elements) {
                                out.push(StructuredBlock {
                                    kind: "tab",
                                    depth,
                                    title_or_label: label,
                                    leading_bold: None,
                                    text: String::new(),
                                });
                                extract_blocks(&t.elements, depth + 1, quote_depth, out);
                            } else {
                                let text = render_prose(&t.elements);
                                if label.is_some() || !text.is_empty() {
                                    out.push(StructuredBlock {
                                        kind: "tab",
                                        depth,
                                        title_or_label: label,
                                        leading_bold: extract_leading_bold(&t.elements),
                                        text,
                                    });
                                }
                            }
                        }
                        TabViewItem::Content(elems) => {
                            extract_blocks(elems, depth, quote_depth, out);
                        }
                    }
                }
            }
            Element::Table(table) => {
                flush_loose(&mut loose, out);
                for row in &table.rows {
                    for cell in &row.cells {
                        let text = render_prose(&cell.elements);
                        if !text.is_empty() {
                            out.push(StructuredBlock {
                                kind: "table_cell",
                                depth,
                                title_or_label: None,
                                leading_bold: extract_leading_bold(&cell.elements),
                                text,
                            });
                        }
                    }
                }
            }
            Element::List { items, .. } => {
                flush_loose(&mut loose, out);
                for item in items.iter() {
                    match item {
                        ListItem::Elements { elements, .. } => {
                            if has_block_descendant(elements.as_slice()) {
                                extract_blocks(
                                    elements.as_slice(),
                                    depth,
                                    quote_depth,
                                    out,
                                );
                            } else {
                                let text = render_prose(elements.as_slice());
                                if !text.is_empty() {
                                    let (kind, eff_depth) = if quote_depth > 0 {
                                        ("blockquote", quote_depth)
                                    } else {
                                        ("paragraph", depth)
                                    };
                                    out.push(StructuredBlock {
                                        kind,
                                        depth: eff_depth,
                                        title_or_label: None,
                                        leading_bold: extract_leading_bold(
                                            elements.iter(),
                                        ),
                                        text,
                                    });
                                }
                            }
                        }
                        ListItem::SubList { element } => {
                            extract_blocks(
                                std::slice::from_ref(element.as_ref()),
                                depth,
                                quote_depth,
                                out,
                            );
                        }
                    }
                }
            }
            Element::DefinitionList(items) => {
                flush_loose(&mut loose, out);
                for item in items {
                    let key = render_prose(&item.key_elements);
                    let val = render_prose(&item.value_elements);
                    let combined = match (key.is_empty(), val.is_empty()) {
                        (true, true) => String::new(),
                        (false, true) => key,
                        (true, false) => val,
                        (false, false) => format!("{key} {val}"),
                    };
                    if !combined.is_empty() {
                        out.push(StructuredBlock {
                            kind: if quote_depth > 0 {
                                "blockquote"
                            } else {
                                "paragraph"
                            },
                            depth: if quote_depth > 0 { quote_depth } else { depth },
                            title_or_label: None,
                            leading_bold: extract_leading_bold(&item.key_elements),
                            text: combined,
                        });
                    }
                }
            }
            Element::WikidotBlockFrame(frame) => {
                flush_loose(&mut loose, out);
                extract_blocks(&frame.children, depth, quote_depth, out);
            }
            Element::Code(_)
            | Element::Style(_)
            | Element::Html { .. }
            | Element::Iframe { .. }
            | Element::Embed(_)
            | Element::EmbedVideo(_)
            | Element::Module(_)
            | Element::Math(_)
            | Element::HorizontalRule
            | Element::TableOfContents { .. }
            | Element::FootnoteBlock { .. }
            | Element::BibliographyBlock { .. } => {
                flush_loose(&mut loose, out);
            }
            _ => loose.push(element),
        }
    }
    flush_loose(&mut loose, out);
}
