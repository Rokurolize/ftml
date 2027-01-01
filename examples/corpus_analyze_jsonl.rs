/*
 * examples/corpus_analyze_jsonl.rs
 *
 * ftml - Library to parse Wikidot text
 * Copyright (C) 2019-2026 Wikijump Team
 */

#[path = "support/corpus_extract.rs"]
mod corpus_extract;

use self::corpus_extract::{
    CREDIT_END_SENTINEL, CREDIT_START_SENTINEL, CreditMarker, StructuredBlock,
    classify_credit_marker, explicit_link_label, extract_blocks, extract_credit_blocks,
    extract_leading_bold, relative_url_target_page, render_prose,
};
use ftml::data::{PageInfo, PageRef, ScoreValue};
use ftml::layout::Layout;
use ftml::parsing::ParseError;
use ftml::render::Render;
use ftml::render::text::TextRender;
use ftml::settings::{WikitextMode, WikitextSettings};
use ftml::tree::{
    ColorElement, Element, FileSource, ImageSource, LinkLabel, LinkLocation, ListItem,
    Module, SyntaxTree, TabViewItem,
};
use ftml_includes::{FetchedPage, IncludeRef, Includer};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io::{self, BufRead, BufWriter, Write};

#[derive(Debug, Deserialize)]
struct AnalyzeInput {
    id: String,
    #[serde(default = "default_site")]
    site: String,
    #[serde(default = "default_page")]
    page: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    source: String,
}

fn default_site() -> String {
    "scp-wiki".to_owned()
}

fn default_page() -> String {
    "page".to_owned()
}

#[derive(Debug, Serialize, PartialEq, Eq)]
struct RecordedInclude {
    target_site: Option<String>,
    target_page: String,
    variables: BTreeMap<String, String>,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
struct RecordedModule {
    name: String,
    arguments: BTreeMap<String, String>,
    has_content_var: bool,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
struct RecordedAttachment {
    owner_site: Option<String>,
    owner_page: Option<String>,
    filename: String,
    element_kind: &'static str,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
struct RecordedRichLink {
    target_site: Option<String>,
    target_page: String,
    label: Option<String>,
    ltype: &'static str,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
struct RecordedError {
    kind: String,
    rule: String,
    span_start: usize,
    span_end: usize,
}

#[derive(Debug, Default, Serialize)]
struct StructuralSkeleton {
    container_counts: BTreeMap<String, usize>,
    collapsible_count: usize,
    tabview_count: usize,
    tab_count: usize,
    table_count: usize,
    table_row_count: usize,
    list_count: usize,
    footnote_count: usize,
    footnote_block_count: usize,
    bibliography_block_count: usize,
    horizontal_rule_count: usize,
    code_blocks: Vec<String>,
    html_blocks: Vec<String>,
    styles: Vec<String>,
    math_blocks: Vec<String>,
    dates: Vec<String>,
    anchors: Vec<String>,
    bibcites: Vec<String>,
    variables: Vec<String>,
}

#[derive(Debug, Serialize)]
struct AnalyzeOutput {
    id: String,
    ok: bool,
    includes: Vec<RecordedInclude>,
    modules: Vec<RecordedModule>,
    attachments: Vec<RecordedAttachment>,
    links: Vec<String>,
    rich_links: Vec<RecordedRichLink>,
    errors: Vec<RecordedError>,
    skeleton: StructuralSkeleton,
    plain_text: String,
    prose_text: String,
    credit_blocks: Vec<String>,
    footnotes: Vec<String>,
    blocks: Vec<StructuredBlock>,
    translatable_labels: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Debug)]
struct RecordingIncluder<'a> {
    recorded: &'a mut Vec<RecordedInclude>,
}

impl<'a, 't> Includer<'t> for RecordingIncluder<'a> {
    type Error = std::convert::Infallible;

    fn include_pages(
        &mut self,
        includes: &[IncludeRef<'t>],
    ) -> Result<Vec<FetchedPage<'t>>, Self::Error> {
        let mut fetched = Vec::with_capacity(includes.len());
        for inc in includes {
            let page_ref = inc.page_ref();
            let mut variables = BTreeMap::new();
            for (k, v) in inc.variables().iter() {
                variables.insert(k.to_string(), v.to_string());
            }
            let replacement = match classify_credit_marker(page_ref.page()) {
                Some(CreditMarker::Start) => CREDIT_START_SENTINEL,
                Some(CreditMarker::End) => CREDIT_END_SENTINEL,
                None => "",
            };
            self.recorded.push(RecordedInclude {
                target_site: page_ref.site().map(|s| s.to_owned()),
                target_page: page_ref.page().to_owned(),
                variables,
            });
            fetched.push(FetchedPage {
                page_ref: page_ref.clone(),
                content: Some(Cow::Borrowed(replacement)),
            });
        }
        Ok(fetched)
    }

    fn no_such_include(
        &mut self,
        _page_ref: &PageRef,
    ) -> Result<Cow<'t, str>, Self::Error> {
        Ok(Cow::Borrowed(""))
    }
}

fn record_file_source(
    src: &FileSource<'_>,
    kind: &'static str,
    out: &mut Vec<RecordedAttachment>,
) {
    match src {
        FileSource::File1 { file } => out.push(RecordedAttachment {
            owner_site: None,
            owner_page: None,
            filename: file.to_string(),
            element_kind: kind,
        }),
        FileSource::File2 { page, file } => out.push(RecordedAttachment {
            owner_site: None,
            owner_page: Some(page.to_string()),
            filename: file.to_string(),
            element_kind: kind,
        }),
        FileSource::File3 { site, page, file } => out.push(RecordedAttachment {
            owner_site: Some(site.to_string()),
            owner_page: Some(page.to_string()),
            filename: file.to_string(),
            element_kind: kind,
        }),
        FileSource::Url(url) => {
            if let Some(rest) = url.strip_prefix("/local--files/")
                && let Some((page, file)) = rest.split_once('/')
            {
                out.push(RecordedAttachment {
                    owner_site: None,
                    owner_page: Some(page.to_owned()),
                    filename: file.to_owned(),
                    element_kind: kind,
                });
            }
        }
    }
}

fn walk_elements(
    elements: &[Element<'_>],
    modules: &mut Vec<RecordedModule>,
    attachments: &mut Vec<RecordedAttachment>,
    links: &mut Vec<String>,
    rich_links: &mut Vec<RecordedRichLink>,
    skeleton: &mut StructuralSkeleton,
    labels: &mut Vec<String>,
) {
    for element in elements {
        match element {
            Element::Container(container) => {
                let key = format!("{:?}", container.ctype());
                *skeleton.container_counts.entry(key).or_insert(0) += 1;
                walk_elements(
                    container.elements(),
                    modules,
                    attachments,
                    links,
                    rich_links,
                    skeleton,
                    labels,
                );
            }
            Element::Module(module) => match module.as_ref() {
                Module::ListPages {
                    arguments, body, ..
                } => {
                    let mut args = BTreeMap::new();
                    for arg in arguments {
                        args.insert(arg.name.to_string(), arg.value.to_string());
                    }
                    modules.push(RecordedModule {
                        name: "ListPages".to_owned(),
                        arguments: args,
                        has_content_var: body.contains("%%content"),
                    });
                }
                Module::Runtime {
                    name,
                    arguments,
                    body,
                } => {
                    let mut args = BTreeMap::new();
                    for arg in arguments {
                        args.insert(arg.name.to_string(), arg.value.to_string());
                    }
                    modules.push(RecordedModule {
                        name: name.to_string(),
                        arguments: args,
                        has_content_var: body.contains("%%content"),
                    });
                }
                Module::Redirect { destination } => {
                    let mut args = BTreeMap::new();
                    if let Some(dest) = destination {
                        args.insert("destination".to_owned(), dest.to_string());
                    }
                    modules.push(RecordedModule {
                        name: "Redirect".to_owned(),
                        arguments: args,
                        has_content_var: false,
                    });
                }
                Module::PageTree {
                    root, show_root, ..
                } => {
                    let mut args = BTreeMap::new();
                    if let Some(r) = root {
                        args.insert("root".to_owned(), r.to_string());
                    }
                    args.insert("showRoot".to_owned(), show_root.to_string());
                    modules.push(RecordedModule {
                        name: "PageTree".to_owned(),
                        arguments: args,
                        has_content_var: false,
                    });
                }
                other => {
                    let name: &'static str = other.into();
                    modules.push(RecordedModule {
                        name: name.to_owned(),
                        arguments: BTreeMap::new(),
                        has_content_var: false,
                    });
                }
            },
            Element::Collapsible(collapsible) => {
                skeleton.collapsible_count += 1;
                if let Some(show) = &collapsible.show_text {
                    labels.push(show.to_string());
                }
                if let Some(hide) = &collapsible.hide_text {
                    labels.push(hide.to_string());
                }
                walk_elements(
                    &collapsible.elements,
                    modules,
                    attachments,
                    links,
                    rich_links,
                    skeleton,
                    labels,
                );
            }
            Element::TabView(tabs) => {
                skeleton.tabview_count += 1;
                skeleton.tab_count += tabs.len();
                for tab in tabs {
                    if let TabViewItem::Tab(t) | TabViewItem::Remote(t) = tab {
                        labels.push(t.label.to_string());
                    }
                    walk_elements(
                        tab.elements(),
                        modules,
                        attachments,
                        links,
                        rich_links,
                        skeleton,
                        labels,
                    );
                }
            }
            Element::Table(table) => {
                skeleton.table_count += 1;
                skeleton.table_row_count += table.rows.len();
                for row in &table.rows {
                    for cell in &row.cells {
                        walk_elements(
                            &cell.elements,
                            modules,
                            attachments,
                            links,
                            rich_links,
                            skeleton,
                            labels,
                        );
                    }
                }
            }
            Element::List { items, .. } => {
                skeleton.list_count += 1;
                for item in items.iter() {
                    match item {
                        ListItem::Elements { elements, .. } => {
                            walk_elements(
                                elements,
                                modules,
                                attachments,
                                links,
                                rich_links,
                                skeleton,
                                labels,
                            );
                        }
                        ListItem::SubList { element } => {
                            walk_elements(
                                std::slice::from_ref(element.as_ref()),
                                modules,
                                attachments,
                                links,
                                rich_links,
                                skeleton,
                                labels,
                            );
                        }
                    }
                }
            }
            Element::DefinitionList(items) => {
                for item in items {
                    walk_elements(
                        &item.key_elements,
                        modules,
                        attachments,
                        links,
                        rich_links,
                        skeleton,
                        labels,
                    );
                    walk_elements(
                        &item.value_elements,
                        modules,
                        attachments,
                        links,
                        rich_links,
                        skeleton,
                        labels,
                    );
                }
            }
            Element::Link {
                ltype, link, label, ..
            } => {
                let explicit_label = explicit_link_label(label);
                match link.as_ref() {
                    LinkLocation::Page(page_ref) => {
                        let target_page = page_ref.page().to_owned();
                        links.push(target_page.clone());
                        rich_links.push(RecordedRichLink {
                            target_site: page_ref.site().map(|s| s.to_owned()),
                            target_page,
                            label: explicit_label,
                            ltype: ltype.name(),
                        });
                    }
                    LinkLocation::Url(url) => {
                        if let Some((target_site, target_page)) =
                            relative_url_target_page(url)
                        {
                            rich_links.push(RecordedRichLink {
                                target_site,
                                target_page,
                                label: explicit_label,
                                ltype: ltype.name(),
                            });
                        }
                    }
                }
                if let LinkLabel::Text(text) = label.as_ref() {
                    labels.push(text.to_string());
                }
            }
            Element::Anchor { elements, .. } => {
                walk_elements(
                    elements,
                    modules,
                    attachments,
                    links,
                    rich_links,
                    skeleton,
                    labels,
                );
            }
            Element::Color(color) => {
                let ColorElement { elements, .. } = color.as_ref();
                walk_elements(
                    elements,
                    modules,
                    attachments,
                    links,
                    rich_links,
                    skeleton,
                    labels,
                );
            }
            Element::WikidotBlockFrame(frame) => {
                walk_elements(
                    &frame.children,
                    modules,
                    attachments,
                    links,
                    rich_links,
                    skeleton,
                    labels,
                );
            }
            Element::Image(img) => {
                match &img.source {
                    ImageSource::Direct(fs) => {
                        record_file_source(fs, "image", attachments)
                    }
                    ImageSource::ImplicitAttachment { file, page, .. } => {
                        attachments.push(RecordedAttachment {
                            owner_site: None,
                            owner_page: page.as_ref().map(|p| p.to_string()),
                            filename: file.to_string(),
                            element_kind: "image",
                        });
                    }
                    _ => {}
                }
                let attrs = img.attributes.get();
                for attr_key in ["alt", "title"] {
                    if let Some(val) = attrs.get(attr_key) {
                        labels.push(val.to_string());
                    }
                }
            }
            Element::FileLink { file, label } => {
                attachments.push(RecordedAttachment {
                    owner_site: None,
                    owner_page: None,
                    filename: file.to_string(),
                    element_kind: "file",
                });
                labels.push(label.to_string());
            }
            Element::Audio(audio) => {
                record_file_source(&audio.source, "audio", attachments);
            }
            Element::Video(video) => {
                record_file_source(&video.source, "video", attachments);
            }
            Element::Code(code) => {
                skeleton.code_blocks.push(code.contents.to_string());
            }
            Element::Html { contents, .. } => {
                skeleton.html_blocks.push(contents.to_string());
            }
            Element::Style(style) => {
                skeleton.styles.push(style.to_string());
            }
            Element::Math(math) => {
                skeleton.math_blocks.push(math.latex_source.to_string());
            }
            Element::MathInline { latex_source } => {
                skeleton.math_blocks.push(latex_source.to_string());
            }
            Element::Date { value, .. } => {
                skeleton.dates.push(format!("{value:?}"));
            }
            Element::AnchorName(name) => {
                skeleton.anchors.push(name.to_string());
            }
            Element::BibliographyCite { label, .. } => {
                skeleton.bibcites.push(label.to_string());
            }
            Element::Variable(var) => {
                skeleton.variables.push(var.to_string());
            }
            Element::Footnote(_) => {
                skeleton.footnote_count += 1;
            }
            Element::FootnoteBlock { .. } => {
                skeleton.footnote_block_count += 1;
            }
            Element::BibliographyBlock { .. } => {
                skeleton.bibliography_block_count += 1;
            }
            Element::HorizontalRule => {
                skeleton.horizontal_rule_count += 1;
            }
            _ => {}
        }
    }
}

fn analyze_one(input: AnalyzeInput) -> AnalyzeOutput {
    let (category, slug) = match input.page.split_once(':') {
        Some((cat, p)) => (Some(Cow::Owned(cat.to_owned())), p.to_owned()),
        None => (None, input.page.clone()),
    };
    let page_info = PageInfo {
        page: Cow::Owned(slug),
        category,
        site: Cow::Owned(input.site.clone()),
        title: Cow::Owned(input.title.unwrap_or_else(|| input.page.clone())),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: input.tags.into_iter().map(Cow::Owned).collect(),
        language: Cow::Borrowed("en"),
    };

    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut recorded_includes = Vec::new();
    let expanded = match ftml::include(
        &input.source,
        &settings,
        RecordingIncluder {
            recorded: &mut recorded_includes,
        },
        || unreachable!(),
    ) {
        Ok((expanded_text, _)) => expanded_text,
        Err(never) => match never {},
    };

    let (mut text, credit_blocks) = extract_credit_blocks(&expanded);

    let mut attachments = Vec::new();
    for inc in &recorded_includes {
        for key in ["image", "name", "filename"] {
            if let Some(val) = inc.variables.get(key)
                && !val.trim().is_empty()
                && !val.starts_with("http://")
                && !val.starts_with("https://")
            {
                attachments.push(RecordedAttachment {
                    owner_site: inc.target_site.clone(),
                    owner_page: None,
                    filename: val.trim().to_owned(),
                    element_kind: "include_arg",
                });
            }
        }
    }

    ftml::preprocess_for_layout(&mut text, settings.layout);
    let tokens = ftml::tokenize(&text);
    let (tree, parse_errors): (SyntaxTree<'_>, Vec<ParseError>) =
        ftml::parse(&tokens, &page_info, &settings).into();

    let mut modules = Vec::new();
    let mut links = Vec::new();
    let mut rich_links = Vec::new();
    let mut skeleton = StructuralSkeleton::default();
    let mut labels = Vec::new();

    walk_elements(
        &tree.elements,
        &mut modules,
        &mut attachments,
        &mut links,
        &mut rich_links,
        &mut skeleton,
        &mut labels,
    );
    for fn_elems in &tree.footnotes {
        walk_elements(
            fn_elems,
            &mut modules,
            &mut attachments,
            &mut links,
            &mut rich_links,
            &mut skeleton,
            &mut labels,
        );
    }

    let plain_text = TextRender.render(&tree, &page_info, &settings);
    let prose_text = render_prose(&tree.elements);
    let footnotes: Vec<String> = tree
        .footnotes
        .iter()
        .map(|fn_elems| render_prose(fn_elems))
        .collect();

    let mut blocks = Vec::new();
    extract_blocks(&tree.elements, 0, 0, &mut blocks);
    for (idx, fn_elems) in tree.footnotes.iter().enumerate() {
        let fn_text = render_prose(fn_elems);
        if !fn_text.is_empty() {
            blocks.push(StructuredBlock {
                kind: "footnote",
                depth: 0,
                title_or_label: Some((idx + 1).to_string()),
                leading_bold: extract_leading_bold(fn_elems),
                text: fn_text,
            });
        }
    }

    let errors = parse_errors
        .into_iter()
        .map(|err| RecordedError {
            kind: format!("{:?}", err.kind()),
            rule: err.rule().to_owned(),
            span_start: err.span().start,
            span_end: err.span().end,
        })
        .collect();

    AnalyzeOutput {
        id: input.id,
        ok: true,
        includes: recorded_includes,
        modules,
        attachments,
        links,
        rich_links,
        errors,
        skeleton,
        plain_text,
        prose_text,
        credit_blocks,
        footnotes,
        blocks,
        translatable_labels: labels,
        error: None,
    }
}

fn main() -> io::Result<()> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut writer = BufWriter::new(stdout.lock());

    for line in stdin.lock().lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let output = match serde_json::from_str::<AnalyzeInput>(trimmed) {
            Ok(input) => analyze_one(input),
            Err(err) => AnalyzeOutput {
                id: String::new(),
                ok: false,
                includes: Vec::new(),
                modules: Vec::new(),
                attachments: Vec::new(),
                links: Vec::new(),
                rich_links: Vec::new(),
                errors: Vec::new(),
                skeleton: StructuralSkeleton::default(),
                plain_text: String::new(),
                prose_text: String::new(),
                credit_blocks: Vec::new(),
                footnotes: Vec::new(),
                blocks: Vec::new(),
                translatable_labels: Vec::new(),
                error: Some(err.to_string()),
            },
        };
        serde_json::to_writer(&mut writer, &output).map_err(io::Error::other)?;
        writer.write_all(b"\n")?;
    }
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_sample(source: &str) -> AnalyzeOutput {
        analyze_one(AnalyzeInput {
            id: "sample".to_owned(),
            site: "scp-wiki".to_owned(),
            page: "scp-test".to_owned(),
            title: Some("SCP-TEST".to_owned()),
            tags: vec!["scp".to_owned()],
            source: source.to_owned(),
        })
    }

    #[test]
    fn strips_includes_and_separates_credit_and_info_blocks() {
        let src = "\
[[include :scp-jp:theme:black-highlighter-theme]]
[[include :scp-jp:credit:start]]
**タイトル:** SCP-173
**原記事:** https://scp-wiki.wikidot.com/scp-173
[[include :scp-jp:credit:otherwise]]
補足
[[include :scp-jp:credit:end]]
[[include :scp-wiki:info:start]]
Author notes here.
[[include :scp-wiki:info:end]]

**特別収容プロトコル:** 施錠保管します。";
        let out = run_sample(src);
        assert!(out.ok);
        assert!(!out.plain_text.contains("[[include"));
        assert!(!out.plain_text.contains("原記事"));
        assert!(!out.plain_text.contains("Author notes"));
        assert!(!out.prose_text.contains("原記事"));
        assert!(out.prose_text.contains("施錠保管します。"));
        assert_eq!(out.credit_blocks.len(), 2);
        assert!(out.credit_blocks[0].contains("https://scp-wiki.wikidot.com/scp-173"));
        assert!(out.credit_blocks[1].contains("Author notes here."));
        assert!(out.includes.iter().any(|i| i.target_page == "credit:start"));
        assert!(out.includes.iter().any(|i| i.target_page == "info:start"));
    }

    #[test]
    fn unclosed_credit_start_does_not_swallow_body() {
        let src = "[[include credit:start]]\nImportant body text remains.";
        let out = run_sample(src);
        assert!(out.ok);
        assert!(out.credit_blocks.is_empty());
        assert!(out.prose_text.contains("Important body text remains."));
    }

    #[test]
    fn extracts_footnotes_and_excludes_code_from_prose() {
        let src = "\
Visible sentence.[[footnote]]重要な脚注テキスト[[/footnote]]

[[code type=\"css\"]]
.secret-code-class { color: red; }
[[/code]]

[[module css]]
.secret-style-class { display: none; }
[[/module]]";
        let out = run_sample(src);
        assert!(out.ok);
        assert_eq!(out.footnotes, vec!["重要な脚注テキスト".to_owned()]);
        assert!(out.prose_text.contains("Visible sentence."));
        assert!(!out.prose_text.contains("secret-code-class"));
        assert!(!out.prose_text.contains("secret-style-class"));
        assert_eq!(out.skeleton.code_blocks.len(), 1);
        assert_eq!(out.skeleton.styles.len(), 1);
        assert!(
            out.blocks
                .iter()
                .any(|b| b.kind == "footnote" && b.text == "重要な脚注テキスト")
        );
    }

    #[test]
    fn extracts_rich_links_preserving_labelled_and_unlabelled_forms() {
        let src = "\
See [[[Three Portlands]]] and [[[three-portlands|スリー・ポートランド]]]
plus [https://scp-wiki.wikidot.com/on-guard-43-hub On Guard 43] and [/site-43 Site-43].";
        let out = run_sample(src);
        assert!(out.ok);
        assert!(out.links.contains(&"three-portlands".to_owned()));
        assert!(out.rich_links.iter().any(|l| {
            l.target_page == "three-portlands"
                && l.target_site.is_none()
                && l.label.is_none()
                && l.ltype == "page"
        }));
        assert!(out.rich_links.iter().any(|l| {
            l.target_page == "three-portlands"
                && l.label.as_deref() == Some("スリー・ポートランド")
        }));
        assert!(out.rich_links.iter().any(|l| {
            l.target_site.as_deref() == Some("scp-wiki")
                && l.target_page == "on-guard-43-hub"
                && l.label.as_deref() == Some("On Guard 43")
        }));
        assert!(out.rich_links.iter().any(|l| {
            l.target_page == "site-43" && l.label.as_deref() == Some("Site-43")
        }));
    }

    #[test]
    fn extracts_structured_blocks_including_dialogue_speakers_tabs_collapsibles_and_tables()
     {
        let src = concat!(
            "+",
            "+ Interview Log\n\n",
            "> **Dr. Clef:** Good morning.\n",
            "> **Dr. Gears:** Proceed.\n\n",
            "[[collapsible show=\"+ Addendum\" hide=\"- Close\"]]\n",
            "**Note:** Hidden addendum prose.\n",
            "[[/collapsible]]\n\n",
            "[[tabview]]\n",
            "[[tab Alpha]]\n",
            "Alpha tab body.\n",
            "[[/tab]]\n",
            "[[/tabview]]\n\n",
            "||~ Header || Value ||"
        );
        let out = run_sample(src);
        assert!(out.ok);
        assert!(
            out.blocks.iter().any(|b| b.kind == "heading"
                && b.depth == 2
                && b.text == "Interview Log")
        );
        assert!(out.blocks.iter().any(|b| {
            b.kind == "blockquote"
                && b.depth == 1
                && b.leading_bold.as_deref() == Some("Dr. Clef:")
                && b.text.contains("Good morning.")
        }));
        assert!(out.blocks.iter().any(|b| {
            b.kind == "blockquote"
                && b.depth == 1
                && b.leading_bold.as_deref() == Some("Dr. Gears:")
                && b.text.contains("Proceed.")
        }));
        assert!(out.blocks.iter().any(|b| {
            b.kind == "collapsible" && b.title_or_label.as_deref() == Some("+ Addendum")
        }));
        assert!(
            out.blocks
                .iter()
                .any(|b| b.kind == "tab" && b.title_or_label.as_deref() == Some("Alpha"))
        );
        assert!(
            out.blocks
                .iter()
                .any(|b| b.kind == "table_cell" && b.text == "Value")
        );
    }

    #[test]
    fn preserves_legacy_json_contract_fields() {
        let out = run_sample("Hello **world**.");
        let value = serde_json::to_value(&out).expect("serialize");
        for key in [
            "id",
            "ok",
            "includes",
            "modules",
            "attachments",
            "links",
            "rich_links",
            "errors",
            "skeleton",
            "plain_text",
            "prose_text",
            "credit_blocks",
            "footnotes",
            "blocks",
            "translatable_labels",
        ] {
            assert!(value.get(key).is_some(), "missing field {key}");
        }
    }
}
