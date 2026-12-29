/*
 * examples/render_html_jsonl.rs
 *
 * ftml - Library to parse Wikidot text
 * Copyright (C) 2019-2026 Wikijump Team
 *
 * This program is free software: you can redistribute it and/or modify
 * it under the terms of the GNU Affero General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 *
 * This program is distributed in the hope that it will be useful,
 * but WITHOUT ANY WARRANTY; without even the implied warranty of
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
 * GNU Affero General Public License for more details.
 *
 * You should have received a copy of the GNU Affero General Public License
 * along with this program. If not, see <http://www.gnu.org/licenses/>.
 */

#[path = "support/user_directory.rs"]
mod user_directory;

use ftml::data::{PageInfo, PageRef, ScoreValue};
use ftml::includes::{FetchedPage, IncludeRef, Includer};
use ftml::layout::Layout;
use ftml::parsing::ParseError;
use ftml::render::html::HtmlRender;
use ftml::render::text::TextRender;
use ftml::render::{PageExistenceResolver, Render};
use ftml::settings::{WikitextMode, WikitextSettings};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead, BufWriter, Write};
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicUsize, Ordering};

const INPUT_SCHEMA: &str = "wikijump_syntax_differential.syntax_case.v1";

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum InputLayout {
    Wikidot,
    Wikijump,
}

impl InputLayout {
    fn layout(self) -> Layout {
        match self {
            Self::Wikidot => Layout::Wikidot,
            Self::Wikijump => Layout::Wikijump,
        }
    }
}

#[derive(Debug, Deserialize)]
struct SyntaxCase {
    schema: String,
    case_id: String,
    source: String,
    title: String,
    page_context: Option<PageContext>,
    layout: Option<InputLayout>,
    existing_pages: Option<Vec<String>>,
    files: Option<Vec<String>>,
    users: Option<user_directory::UserDirectory>,
    page_titles: Option<HashMap<String, String>>,
    include_pages: Option<HashMap<String, String>>,
    tags: Option<Vec<String>>,
}

struct PageFixtureResolver {
    files: Option<Vec<String>>,
    pages: Option<HashSet<String>>,
    titles: HashMap<String, String>,
}

impl PageExistenceResolver for PageFixtureResolver {
    fn current_page_images(&self) -> Option<&[String]> {
        self.files.as_deref()
    }

    fn page_exists(&self, _site: &str, page: &str) -> bool {
        match &self.pages {
            Some(pages) => pages.contains(page) || self.titles.contains_key(page),
            None => true,
        }
    }

    fn page_title(&self, _site: &str, page: &str) -> Option<String> {
        self.titles.get(page).cloned()
    }
}

struct MapIncluder<'a>(&'a HashMap<String, String>);

impl<'t, 'a> Includer<'t> for MapIncluder<'a> {
    type Error = ();

    fn include_pages(
        &mut self,
        includes: &[IncludeRef<'t>],
    ) -> Result<Vec<FetchedPage<'t>>, Self::Error> {
        Ok(includes
            .iter()
            .map(|inc| {
                let page_ref = inc.page_ref().clone();
                // A payload may record a cross-site page under its wikitext
                // spelling (":site:page"); a bare key only ever serves a
                // site-less reference, so cross-site includes stay
                // unresolved unless the payload names the site explicitly.
                let content = match page_ref.site() {
                    Some(site) => self
                        .0
                        .get(&format!(":{site}:{}", page_ref.page()))
                        .map(|body| Cow::Owned(body.clone())),
                    None => self
                        .0
                        .get(page_ref.page())
                        .map(|body| Cow::Owned(body.clone())),
                };
                FetchedPage { page_ref, content }
            })
            .collect())
    }

    fn no_such_include(
        &mut self,
        page_ref: &PageRef,
    ) -> Result<Cow<'t, str>, Self::Error> {
        let page = page_ref.page();
        let origin = page_ref
            .site()
            .map(|site| format!("https://{site}.wikidot.com"))
            .unwrap_or_default();
        let edit_href = if page.is_empty() {
            format!("{origin}/edit/true")
        } else {
            format!("{origin}/{page}/edit/true")
        };
        Ok(Cow::Owned(format!(
            r#"
[[div class="error-block"]]
Included page "{page}" does not exist ([{edit_href} create it now])
[[/div]]
"#
        )))
    }
}

#[derive(Debug, Deserialize)]
struct PageContext {
    site: String,
    page: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Status {
    Rendered,
    InputError,
}

#[derive(Debug, Serialize)]
struct RenderResult {
    case_id: Option<String>,
    status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    html: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    parse_errors: Vec<ParseError>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Debug, Serialize)]
struct CompactRenderResult<'a> {
    case_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    html: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a str>,
}

impl RenderResult {
    fn input_error(case_id: Option<String>, error: impl Into<String>) -> Self {
        Self {
            case_id,
            status: Status::InputError,
            html: None,
            text: None,
            parse_errors: Vec::new(),
            error: Some(error.into()),
        }
    }

    fn compact(&self) -> CompactRenderResult<'_> {
        CompactRenderResult {
            case_id: self.case_id.as_deref(),
            html: self.html.as_deref(),
            error: self.error.as_deref(),
        }
    }
}

fn page_info(
    title: String,
    context: Option<PageContext>,
    tags: Option<Vec<String>>,
) -> PageInfo<'static> {
    let context = context.unwrap_or_else(|| PageContext {
        site: "syntax-differential".to_owned(),
        page: "syntax-differential".to_owned(),
    });
    PageInfo {
        page: Cow::Owned(context.page),
        category: None,
        site: Cow::Owned(context.site),
        title: Cow::Owned(title),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: tags
            .unwrap_or_default()
            .into_iter()
            .map(Cow::Owned)
            .collect(),
        language: Cow::Borrowed("en"),
    }
}

fn render_case(case: SyntaxCase, html_only: bool) -> RenderResult {
    if case.schema != INPUT_SCHEMA {
        return RenderResult::input_error(
            Some(case.case_id),
            format!(
                "unsupported schema {:?}; expected {INPUT_SCHEMA:?}",
                case.schema
            ),
        );
    }

    let layout = case.layout.unwrap_or(InputLayout::Wikidot).layout();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
    let page_info = page_info(case.title, case.page_context, case.tags);
    let mut source = match &case.include_pages {
        Some(pages) if !pages.is_empty() => {
            // The reference's Include rule re-runs its substitution pass
            // over the whole source until it stops changing, up to ten
            // levels, so an include inside an included page expands too.
            let mut expanded = case.source;
            for _ in 0..10 {
                match ftml::include(&expanded, &settings, MapIncluder(pages), || ()) {
                    Ok((next, _)) if next != expanded => expanded = next,
                    Ok(_) => break,
                    Err(()) => break,
                }
            }
            expanded
        }
        _ => case.source,
    };
    ftml::preprocess_for_layout(&mut source, settings.layout);
    let tokenization = ftml::tokenize(&source);
    let users = case.users;
    let parsed = match &users {
        Some(users) => ftml::parsing::parse_with_user_info(
            &tokenization,
            &page_info,
            &settings,
            users,
        ),
        None => ftml::parse(&tokenization, &page_info, &settings),
    };
    let (tree, parse_errors) = parsed.into();
    let has_page_directory = case.existing_pages.is_some() || case.page_titles.is_some();
    let pages =
        (case.files.is_some() || has_page_directory).then(|| PageFixtureResolver {
            files: case.files,
            pages: has_page_directory.then(|| {
                case.existing_pages
                    .unwrap_or_default()
                    .into_iter()
                    .collect()
            }),
            titles: case.page_titles.unwrap_or_default(),
        });
    let html = match (&pages, &users) {
        (Some(pages), Some(users)) => {
            HtmlRender.render_with_resolvers(&tree, &page_info, &settings, pages, users)
        }
        (Some(pages), None) => {
            HtmlRender.render_with_page_existence(&tree, &page_info, &settings, pages)
        }
        (None, Some(users)) => {
            HtmlRender.render_with_user_info(&tree, &page_info, &settings, users)
        }
        (None, None) => HtmlRender.render(&tree, &page_info, &settings),
    }
    .body;
    let text = (!html_only).then(|| TextRender.render(&tree, &page_info, &settings));

    RenderResult {
        case_id: Some(case.case_id),
        status: Status::Rendered,
        html: Some(html),
        text,
        parse_errors,
        error: None,
    }
}

fn render_line(row: Result<&str, &str>, html_only: bool) -> RenderResult {
    match row {
        Ok(trimmed) => match serde_json::from_str(trimmed) {
            Ok(case) => render_case(case, html_only),
            Err(error) => RenderResult::input_error(None, error.to_string()),
        },
        Err(error) => RenderResult::input_error(None, error),
    }
}

fn default_jobs() -> usize {
    std::thread::available_parallelism().map_or(1, NonZeroUsize::get)
}

fn parse_jobs_value(raw: &str) -> io::Result<usize> {
    raw.parse::<NonZeroUsize>()
        .map(NonZeroUsize::get)
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("invalid --jobs value {raw:?}; expected positive integer"),
            )
        })
}

#[derive(Debug, PartialEq, Eq)]
struct CliOptions {
    html_only: bool,
    jobs: usize,
}

fn parse_args(args: impl IntoIterator<Item = String>) -> io::Result<CliOptions> {
    let mut html_only = false;
    let mut jobs = default_jobs();
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        if arg == "--html-only" {
            html_only = true;
        } else if arg == "--jobs" {
            let value = iter.next().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "--jobs requires a value")
            })?;
            jobs = parse_jobs_value(&value)?;
        } else if let Some(value) = arg.strip_prefix("--jobs=") {
            jobs = parse_jobs_value(value)?;
        }
    }
    Ok(CliOptions { html_only, jobs })
}

fn process_lines_with_options(
    mut input: impl BufRead,
    mut output: impl Write,
    html_only: bool,
    jobs: usize,
) -> io::Result<()> {
    let mut rows: Vec<Result<String, String>> = Vec::new();
    let mut line = String::new();
    loop {
        line.clear();
        match input.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
                rows.push(Ok(trimmed.to_owned()));
            }
            Err(error) => rows.push(Err(error.to_string())),
        }
    }

    let worker_count = jobs.max(1).min(rows.len());
    if worker_count <= 1 {
        for row in &rows {
            let result = render_line(row.as_deref().map_err(String::as_str), html_only);
            if html_only {
                serde_json::to_writer(&mut output, &result.compact())
            } else {
                serde_json::to_writer(&mut output, &result)
            }
            .map_err(io::Error::other)?;
            output.write_all(b"\n")?;
        }
        output.flush()?;
        return Ok(());
    }

    let next_index = AtomicUsize::new(0);
    let rows_ref = rows.as_slice();
    let worker_batches: Vec<io::Result<Vec<(usize, String)>>> =
        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(worker_count);
            for _ in 0..worker_count {
                handles.push(scope.spawn(|| {
                    let mut local = Vec::new();
                    loop {
                        let idx = next_index.fetch_add(1, Ordering::Relaxed);
                        if idx >= rows_ref.len() {
                            break;
                        }
                        let result = render_line(
                            rows_ref[idx].as_deref().map_err(String::as_str),
                            html_only,
                        );
                        let serialized = if html_only {
                            serde_json::to_string(&result.compact())
                        } else {
                            serde_json::to_string(&result)
                        }
                        .map_err(io::Error::other)?;
                        local.push((idx, serialized));
                    }
                    Ok(local)
                }));
            }
            handles
                .into_iter()
                .map(|handle| handle.join().expect("render worker panicked"))
                .collect()
        });

    let mut ordered: Vec<Option<String>> = vec![None; rows.len()];
    for batch in worker_batches {
        for (idx, serialized) in batch? {
            ordered[idx] = Some(serialized);
        }
    }
    for serialized in ordered.into_iter().flatten() {
        output.write_all(serialized.as_bytes())?;
        output.write_all(b"\n")?;
    }
    output.flush()?;
    Ok(())
}

#[cfg(test)]
fn process_lines(input: impl BufRead, output: impl Write) -> io::Result<()> {
    process_lines_with_options(input, output, false, 1)
}

fn main() -> io::Result<()> {
    let options = parse_args(std::env::args().skip(1))?;
    let writer = BufWriter::with_capacity(256 * 1024, io::stdout().lock());
    process_lines_with_options(
        io::stdin().lock(),
        writer,
        options.html_only,
        options.jobs,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::io::Cursor;

    #[test]
    fn processes_multiple_cases_and_emits_wikidot_html() {
        let input = concat!(
            r#"{"schema":"wikijump_syntax_differential.syntax_case.v1","case_id":"plain","source":"**Alpha**","title":"Plain"}"#,
            "\n",
            r#"{"schema":"wikijump_syntax_differential.syntax_case.v1","case_id":"collapsible","source":"[[collapsible show=\"+ Show\" hide=\"- Hide\"]]\nBody\n[[/collapsible]]","title":"Collapsible"}"#,
            "\n",
        );
        let mut output = Vec::new();

        process_lines(Cursor::new(input), &mut output).expect("process syntax cases");

        let results: Vec<Value> = String::from_utf8(output)
            .expect("JSONL is UTF-8")
            .lines()
            .map(|line| serde_json::from_str(line).expect("result is JSON"))
            .collect();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0]["case_id"], "plain");
        assert_eq!(results[0]["status"], "rendered");
        assert_eq!(results[0]["html"], "<p><strong>Alpha</strong></p>");
        assert_eq!(results[1]["case_id"], "collapsible");
        assert_eq!(results[1]["status"], "rendered");
        assert!(
            results[1]["html"]
                .as_str()
                .expect("HTML string")
                .contains(r#"<div class="collapsible-block">"#),
        );
    }

    #[test]
    fn optional_layout_selects_wikijump_without_changing_the_default() {
        let input = concat!(
            r#"{"schema":"wikijump_syntax_differential.syntax_case.v1","case_id":"default","source":"[[a href=\"/x\"]]X[[/a]]","title":"Default"}"#,
            "\n",
            r#"{"schema":"wikijump_syntax_differential.syntax_case.v1","case_id":"wikijump","source":"[[a href=\"/x\"]]X[[/a]]","title":"Wikijump","layout":"wikijump"}"#,
            "\n",
        );
        let mut output = Vec::new();
        process_lines(Cursor::new(input), &mut output).expect("process syntax cases");
        let results: Vec<Value> = String::from_utf8(output)
            .expect("JSONL is UTF-8")
            .lines()
            .map(|line| serde_json::from_str(line).expect("result is JSON"))
            .collect();
        assert_eq!(results[0]["html"], "<p><a href=\"/x\">X</a></p>");
        assert_eq!(
            results[1]["html"],
            "<p><a class=\"wj-anchor\" href=\"/x\">X</a></p>"
        );
    }

    #[test]
    fn existing_pages_control_the_newpage_class() {
        let input = concat!(
            r#"{"schema":"wikijump_syntax_differential.syntax_case.v1","case_id":"undeclared","source":"[[[!banana:Missing provider]]]","title":"T"}"#,
            "\n",
            r#"{"schema":"wikijump_syntax_differential.syntax_case.v1","case_id":"missing","source":"[[[!banana:Missing provider]]]","title":"T","existing_pages":[]}"#,
            "\n",
            r#"{"schema":"wikijump_syntax_differential.syntax_case.v1","case_id":"present","source":"[[[!banana:Missing provider]]]","title":"T","existing_pages":["banana:missing-provider"]}"#,
            "\n",
            r#"{"schema":"wikijump_syntax_differential.syntax_case.v1","case_id":"files-only","source":"[[[!banana:Missing provider]]]","title":"T","files":[]}"#,
            "\n",
        );
        let mut output = Vec::new();
        process_lines(Cursor::new(input), &mut output).expect("process syntax cases");
        let results: Vec<Value> = String::from_utf8(output)
            .expect("JSONL is UTF-8")
            .lines()
            .map(|line| serde_json::from_str(line).expect("result is JSON"))
            .collect();
        assert_eq!(
            results[0]["html"],
            "<p><a href=\"/banana:missing-provider\">Missing provider</a></p>"
        );
        assert_eq!(
            results[1]["html"],
            "<p><a class=\"newpage\" href=\"/banana:missing-provider\">Missing provider</a></p>"
        );
        assert_eq!(
            results[2]["html"],
            "<p><a href=\"/banana:missing-provider\">Missing provider</a></p>"
        );
        assert_eq!(
            results[3]["html"],
            "<p><a href=\"/banana:missing-provider\">Missing provider</a></p>"
        );
    }

    #[test]
    fn recorded_users_drive_toc_labels_and_slug_lookup() {
        let input = concat!(
            r#"{"schema":"wikijump_syntax_differential.syntax_case.v1","case_id":"toc-missing","source":"[[toc]]\n+ [[user xiy]]","title":"T","users":{"xiy":null}}"#,
            "\n",
            r#"{"schema":"wikijump_syntax_differential.syntax_case.v1","case_id":"spaced","source":"[[user Lt Flops]]","title":"T","users":{"lt-flops":{"id":42,"name":"Lt Flops"}}}"#,
            "\n",
            r#"{"schema":"wikijump_syntax_differential.syntax_case.v1","case_id":"null-entry","source":"[[user Lt Flops]]","title":"T","users":{"lt-flops":null}}"#,
            "\n",
        );
        let mut output = Vec::new();
        process_lines(Cursor::new(input), &mut output).expect("process syntax cases");
        let results: Vec<Value> = String::from_utf8(output)
            .expect("JSONL is UTF-8")
            .lines()
            .map(|line| serde_json::from_str(line).expect("result is JSON"))
            .collect();
        let toc_html = results[0]["html"].as_str().expect("HTML string");
        assert!(
            toc_html.contains(
                r##"<a href="#toc0">xiy does not match any existing user name</a>"##
            ),
            "{toc_html}"
        );
        assert!(
            toc_html.contains("<em>xiy</em> does not match any existing user name"),
            "{toc_html}"
        );
        assert!(!toc_html.contains(">xiy</a>"), "{toc_html}");
        assert_eq!(
            results[1]["html"],
            "<p><span class=\"printuser\"><a href=\"https://www.wikidot.com/user:info/lt-flops\" onclick=\"WIKIDOT.page.listeners.userInfo(42); return false;\">Lt Flops</a></span></p>"
        );
        assert_eq!(
            results[2]["html"],
            "<p><span class=\"error-inline\"><em>Lt Flops</em> does not match any existing user name</span></p>"
        );
    }

    #[test]
    fn blank_include_create_link_stays_on_the_wiki() {
        let input = concat!(
            r#"{"schema":"wikijump_syntax_differential.syntax_case.v1","case_id":"blank","source":"[[include  ]]","title":"T","include_pages":{"muse-probe-r2link-free-exists":"FREELINK TARGET ONE"}}"#,
            "\n",
        );
        let mut output = Vec::new();
        process_lines(Cursor::new(input), &mut output).expect("process syntax cases");
        let results: Vec<Value> = String::from_utf8(output)
            .expect("JSONL is UTF-8")
            .lines()
            .map(|line| serde_json::from_str(line).expect("result is JSON"))
            .collect();
        assert_eq!(
            results[0]["html"],
            r#"<div class="error-block"><p>Included page &quot;&quot; does not exist (<a href="/edit/true">create it now</a>)</p></div>"#
        );
    }

    #[test]
    fn malformed_json_does_not_stop_later_cases() {
        let input = concat!(
            "{not json}\n",
            r#"{"schema":"wikijump_syntax_differential.syntax_case.v1","case_id":"later","source":"Later","title":"Later"}"#,
            "\n",
        );
        let mut output = Vec::new();

        process_lines(Cursor::new(input), &mut output).expect("process syntax cases");

        let results: Vec<Value> = String::from_utf8(output)
            .expect("JSONL is UTF-8")
            .lines()
            .map(|line| serde_json::from_str(line).expect("result is JSON"))
            .collect();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0]["status"], "input-error");
        assert!(results[0]["error"].is_string());
        assert_eq!(results[1]["case_id"], "later");
        assert_eq!(results[1]["status"], "rendered");
    }

    #[test]
    fn html_only_emits_compact_rows_without_metadata() {
        let input = concat!(
            r#"{"schema":"wikijump_syntax_differential.syntax_case.v1","case_id":"plain","source":"**Alpha**","title":"Plain"}"#,
            "\n{not json}\n",
        );
        let mut output = Vec::new();

        process_lines_with_options(Cursor::new(input), &mut output, true, 1)
            .expect("process syntax cases");

        let results: Vec<Value> = String::from_utf8(output)
            .expect("JSONL is UTF-8")
            .lines()
            .map(|line| serde_json::from_str(line).expect("result is JSON"))
            .collect();
        assert_eq!(
            results[0],
            serde_json::json!({
                "case_id": "plain",
                "html": "<p><strong>Alpha</strong></p>",
            })
        );
        assert_eq!(results[1]["case_id"], Value::Null);
        assert!(results[1]["error"].is_string());
        assert!(results[1].get("html").is_none());
        assert!(results[1].get("status").is_none());
    }

    #[test]
    fn page_titles_resolve_empty_pipe_links_and_include_pages_expand() {
        let input = concat!(
            r#"{"schema":"wikijump_syntax_differential.syntax_case.v1","case_id":"titles","source":"[[[muse-probe-r2link-free-exists|]]] [[[muse-probe-agy-hunt-title-target|]]]","title":"T","layout":"wikidot","page_titles":{"muse-probe-r2link-free-exists":"probe exists","muse-probe-agy-hunt-title-target":"Hunt's \"Title\" & <Test>"}}"#,
            "\n",
            r#"{"schema":"wikijump_syntax_differential.syntax_case.v1","case_id":"inc","source":"[[include muse-probe-r2link-free-exists]]\n\n[[[muse-probe-r2link-free-exists|]]]","title":"T","layout":"wikidot","page_titles":{"muse-probe-r2link-free-exists":"probe exists"},"include_pages":{"muse-probe-r2link-free-exists":"FREELINK TARGET ONE"}}"#,
            "\n",
            r#"{"schema":"wikijump_syntax_differential.syntax_case.v1","case_id":"inc-cross-site","source":"[[include :sandbox-for-codex.wikidot.com.:muse-probe-r2link-free-exists]]\n\n[[include _default:muse-probe-r2link-free-exists]]","title":"T","layout":"wikidot","include_pages":{"muse-probe-r2link-free-exists":"FREELINK TARGET ONE"}}"#,
            "\n",
        );
        let mut out = Vec::new();
        process_lines(Cursor::new(input), &mut out).unwrap();
        let rows: Vec<serde_json::Value> = std::str::from_utf8(&out)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(rows.len(), 3);
        assert_eq!(
            rows[0]["html"],
            r#"<p><a href="/muse-probe-r2link-free-exists">probe exists</a> <a href="/muse-probe-agy-hunt-title-target">Hunt's &quot;Title&quot; &amp; &lt;Test&gt;</a></p>"#
        );
        assert_eq!(
            rows[1]["html"],
            r#"<p>FREELINK TARGET ONE</p><p><a href="/muse-probe-r2link-free-exists">probe exists</a></p>"#
        );
        assert_eq!(
            rows[2]["html"],
            r#"<div class="error-block"><p>Included page &quot;muse-probe-r2link-free-exists&quot; does not exist (<a href="https://sandbox-for-codex.wikidot.com..wikidot.com/muse-probe-r2link-free-exists/edit/true">create it now</a>)</p></div><p>FREELINK TARGET ONE</p>"#
        );
    }

    #[test]
    fn cross_site_include_resolves_only_with_site_qualified_key() {
        let input = concat!(
            r#"{"schema":"wikijump_syntax_differential.syntax_case.v1","case_id":"qualified","source":"[[include :scp-wiki:component:license-box-end]]","title":"T","layout":"wikidot","include_pages":{":scp-wiki:component:license-box-end":"CROSS SITE BODY"}}"#,
            "\n",
            r#"{"schema":"wikijump_syntax_differential.syntax_case.v1","case_id":"bare","source":"[[include :scp-wiki:component:license-box-end]]","title":"T","layout":"wikidot","include_pages":{"component:license-box-end":"CROSS SITE BODY"}}"#,
            "\n",
        );
        let mut out = Vec::new();
        process_lines(Cursor::new(input), &mut out).unwrap();
        let rows: Vec<serde_json::Value> = std::str::from_utf8(&out)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["html"], r#"<p>CROSS SITE BODY</p>"#);
        assert!(
            rows[1]["html"].as_str().unwrap().contains("does not exist"),
            "bare key must not serve a cross-site include: {}",
            rows[1]["html"]
        );
    }

    #[test]
    fn nested_includes_expand_like_the_reference() {
        let input = concat!(
            r#"{"schema":"wikijump_syntax_differential.syntax_case.v1","case_id":"nested","source":"[[include outer x=1]]","title":"T","layout":"wikidot","include_pages":{"outer":"[[include inner x={$x}]]","inner":"INNER {$x}"}}"#,
            "\n",
        );
        let mut out = Vec::new();
        process_lines(Cursor::new(input), &mut out).unwrap();
        let row: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(row["html"], r#"<p>INNER 1</p>"#);
    }

    #[test]
    fn recorded_user_avatar_renders_avatar_php_url() {
        let input = r#"{"schema":"wikijump_syntax_differential.syntax_case.v1","case_id":"avatar","source":"[[*user Sirens]]","title":"T","layout":"wikidot","users":{"sirens":{"id":2802387,"name":"Sirens","avatar":"e14a6f90cde3440d4efb3e06291422f2"}}}"#;
        let mut out = Vec::new();
        process_lines(Cursor::new(input), &mut out).unwrap();
        let row: serde_json::Value = serde_json::from_slice(&out).unwrap();
        let html = row["html"].as_str().unwrap();
        assert!(
            html.contains(
                "https://www.wikidot.com/avatar.php?userid=2802387&amp;size=small&amp;v=e14a6f90cde3440d4efb3e06291422f2"
            ),
            "avatar.php URL missing: {html}"
        );
    }

    #[test]
    fn page_info_uses_the_case_title() {
        assert_eq!(
            page_info("Exact case title".to_owned(), None, None).title,
            "Exact case title"
        );
    }

    #[test]
    fn tags_drive_iftags_evaluation() {
        let input = r#"{"schema":"wikijump_syntax_differential.syntax_case.v1","case_id":"tags","source":"[[iftags a]]yes[[/iftags]]\n\n[[iftags -a]]no[[/iftags]]","title":"T","layout":"wikidot","tags":["a"]}"#;
        let mut out = Vec::new();
        process_lines(Cursor::new(input), &mut out).unwrap();
        let row: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(row["html"], "<p>yes</p>");
    }

    #[test]
    fn page_info_uses_the_requested_preview_context() {
        let info = page_info(
            "Preview".to_owned(),
            Some(PageContext {
                site: "sandbox-for-codex".to_owned(),
                page: String::new(),
            }),
            None,
        );
        assert_eq!(info.site, "sandbox-for-codex");
        assert_eq!(info.page, "");
    }

    #[test]
    fn parallel_jobs_preserve_exact_input_order_and_bytes() {
        let mut input = String::new();
        for idx in 0..32 {
            if idx == 11 {
                input.push_str("{not json}\n");
            } else {
                input.push_str(&format!(
                    r#"{{"schema":"wikijump_syntax_differential.syntax_case.v1","case_id":"case-{idx}","source":"**Item {idx}**","title":"Title {idx}"}}"#
                ));
                input.push('\n');
            }
        }
        let mut single = Vec::new();
        let mut parallel = Vec::new();
        process_lines_with_options(Cursor::new(&input), &mut single, true, 1)
            .expect("single-threaded render");
        process_lines_with_options(Cursor::new(&input), &mut parallel, true, 4)
            .expect("parallel render");
        assert_eq!(single, parallel);
    }

    #[test]
    fn parse_args_supports_jobs_flags() {
        let parsed = parse_args([
            "--html-only".to_owned(),
            "--jobs".to_owned(),
            "4".to_owned(),
        ])
        .expect("parse --jobs N");
        assert_eq!(
            parsed,
            CliOptions {
                html_only: true,
                jobs: 4,
            }
        );
        let parsed_eq = parse_args(["--jobs=2".to_owned()]).expect("parse --jobs=N");
        assert_eq!(
            parsed_eq,
            CliOptions {
                html_only: false,
                jobs: 2,
            }
        );
        assert!(parse_args(["--jobs".to_owned(), "0".to_owned()]).is_err());
    }
}
