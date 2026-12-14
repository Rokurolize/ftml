/*
 * examples/corpus_analyze_jsonl.rs
 *
 * ftml - Library to parse Wikidot text
 * Copyright (C) 2019-2026 Wikijump Team
 *
 * Streaming JSONL corpus analyzer for translation & corpus pipelines:
 * - Ingest-time extraction of [[include]], [[module ListPages]] / Redirect / PageTree,
 *   attachments ([[image]], [[file]], [[gallery]], audio/video), and internal links.
 * - Language-agnostic structural AST skeleton for EN-vs-JP parity validation.
 * - Reader-visible plain text + translatable labels for 3-tier semantic drift diffing.
 */

use ftml::data::{PageInfo, PageRef, ScoreValue};
use ftml::layout::Layout;
use ftml::parsing::ParseError;
use ftml::render::Render;
use ftml::render::text::TextRender;
use ftml::settings::{WikitextMode, WikitextSettings};
use ftml::tree::{
    Element, FileSource, ImageSource, LinkLabel, LinkLocation, ListItem, Module,
    SyntaxTree, TabViewItem,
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

#[derive(Debug, Serialize)]
struct RecordedInclude {
    target_site: Option<String>,
    target_page: String,
    variables: BTreeMap<String, String>,
}

#[derive(Debug, Serialize)]
struct RecordedModule {
    name: String,
    arguments: BTreeMap<String, String>,
    has_content_var: bool,
}

#[derive(Debug, Serialize)]
struct RecordedAttachment {
    owner_site: Option<String>,
    owner_page: Option<String>,
    filename: String,
    element_kind: &'static str,
}

#[derive(Debug, Serialize)]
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
    errors: Vec<RecordedError>,
    skeleton: StructuralSkeleton,
    plain_text: String,
    translatable_labels: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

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
            self.recorded.push(RecordedInclude {
                target_site: page_ref.site().map(|s| s.to_owned()),
                target_page: page_ref.page().to_owned(),
                variables,
            });
            fetched.push(FetchedPage {
                page_ref: page_ref.clone(),
                content: Some(Cow::Borrowed("")),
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
            if let Some(rest) = url.strip_prefix("/local--files/") {
                if let Some((page, file)) = rest.split_once('/') {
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
}

fn walk_elements(
    elements: &[Element<'_>],
    modules: &mut Vec<RecordedModule>,
    attachments: &mut Vec<RecordedAttachment>,
    links: &mut Vec<String>,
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
                    skeleton,
                    labels,
                );
            }
            Element::Module(module) => match module {
                Module::ListPages { arguments, body } => {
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
                            skeleton,
                            labels,
                        );
                    }
                }
            }
            Element::List { items, .. } => {
                skeleton.list_count += 1;
                for item in items {
                    match item {
                        ListItem::Elements { elements, .. } => {
                            walk_elements(
                                elements,
                                modules,
                                attachments,
                                links,
                                skeleton,
                                labels,
                            );
                        }
                        ListItem::SubList { element } => {
                            walk_elements(
                                std::slice::from_ref(element),
                                modules,
                                attachments,
                                links,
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
                        skeleton,
                        labels,
                    );
                    walk_elements(
                        &item.value_elements,
                        modules,
                        attachments,
                        links,
                        skeleton,
                        labels,
                    );
                }
            }
            Element::Link { link, label, .. } => {
                if let LinkLocation::Page(page_ref) = link {
                    links.push(page_ref.page().to_owned());
                }
                if let LinkLabel::Text(text) = label {
                    labels.push(text.to_string());
                }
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
            Element::Audio { source, .. } => {
                record_file_source(source, "audio", attachments);
            }
            Element::Video { source, .. } => {
                record_file_source(source, "video", attachments);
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
    let _ = ftml::include(
        &input.source,
        &settings,
        RecordingIncluder {
            recorded: &mut recorded_includes,
        },
        || unreachable!(),
    );

    let mut attachments = Vec::new();
    for inc in &recorded_includes {
        for key in ["image", "name", "filename"] {
            if let Some(val) = inc.variables.get(key) {
                if !val.trim().is_empty()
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
    }

    let mut text = input.source;
    ftml::preprocess_for_layout(&mut text, settings.layout);
    let tokens = ftml::tokenize(&text);
    let (tree, parse_errors): (SyntaxTree<'_>, Vec<ParseError>) =
        ftml::parse(&tokens, &page_info, &settings).into();

    let mut modules = Vec::new();
    let mut links = Vec::new();
    let mut skeleton = StructuralSkeleton::default();
    let mut labels = Vec::new();

    walk_elements(
        &tree.elements,
        &mut modules,
        &mut attachments,
        &mut links,
        &mut skeleton,
        &mut labels,
    );
    for fn_elems in &tree.footnotes {
        walk_elements(
            fn_elems,
            &mut modules,
            &mut attachments,
            &mut links,
            &mut skeleton,
            &mut labels,
        );
    }

    let plain_text = TextRender.render(&tree, &page_info, &settings);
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
        errors,
        skeleton,
        plain_text,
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
                errors: Vec::new(),
                skeleton: StructuralSkeleton::default(),
                plain_text: String::new(),
                translatable_labels: Vec::new(),
                error: Some(err.to_string()),
            },
        };
        serde_json::to_writer(&mut writer, &output).map_err(io::Error::other)?;
        writer.write_all(b"\n")?;
    }
    writer.flush()
}
