use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::Render;
use ftml::render::html::HtmlRender;
use ftml::render::text::TextRender;
use ftml::settings::{WikitextMode, WikitextSettings};
use log::{LevelFilter, Log, Metadata, Record};
use std::borrow::Cow;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Once;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

const MUTANT_COUNT: usize = 20_000;

struct DiscardLogger;

impl Log for DiscardLogger {
    fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
        true
    }

    fn log(&self, _record: &Record<'_>) {}

    fn flush(&self) {}
}

fn enable_trace_logging() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        if log::set_logger(&DiscardLogger).is_ok() {
            log::set_max_level(LevelFilter::Trace);
        }
        log::logger().flush();
    });
}

const MUTATION_FRAGMENTS: &[&str] = &[
    "[[",
    "]]",
    "[[div]]",
    "[[/div]]",
    "[[div_]]",
    "[[/div_]]",
    "[[span]]",
    "[[/span]]",
    "[[span class=\"x\"]]",
    "[[iftags ]]",
    "[[iftags -x]]",
    "[[iftags +x]]",
    "[[/iftags]]",
    "[[ifcategory x]]",
    "[[/ifcategory]]",
    "[[list]]",
    "[[/list]]",
    "[[ul]]",
    "[[/ul]]",
    "[[ol]]",
    "[[/ol]]",
    "[[li]]",
    "[[/li]]",
    "[[li_]]",
    "[[/li_]]",
    "[[ul_]]",
    "[[/ul_]]",
    "[[ol_]]",
    "[[/ol_]]",
    "[[table]]",
    "[[/table]]",
    "[[tr]]",
    "[[/tr]]",
    "[[td]]",
    "[[/td]]",
    "[[collapsible]]",
    "[[/collapsible]]",
    "[[footnote]]",
    "[[/footnote]]",
    "[[footnoteblock]]",
    "[[bibliography]]",
    "[[/bibliography]]",
    "[[code]]",
    "[[/code]]",
    "[[math]]",
    "[[/math]]",
    "[[toc]]",
    "[[include  ]]",
    "[[module]]",
    "[[/module]]",
    "[[html]]",
    "[[/html]]",
    "[[nowiki]]",
    "[[/nowiki]]",
    "[[raw]]",
    "[[/raw]]",
    "[[note]]",
    "[[/note]]",
    "[[tabview]]",
    "[[tab]]",
    "[[/tab]]",
    "[[/tabview]]",
    "[[=]]",
    "[[/=]]",
    "[[==]]",
    "[[/==]]",
    "[[>]]",
    "[[/>]]",
    "[[<]]",
    "[[/>]]",
    "[[user x]]",
    "[[a href=\"x\"]]",
    "[[/a]]",
    "[[a_]]",
    "[[/a_]]",
    "[[[x|y]]]",
    "[[[x]]]",
    "[[button x]]",
    "[[iframe x]]",
    "[[image x]]",
    "[[gallery]]",
    "[[date ]]",
    "[[size 100%]]",
    "[[/size]]",
    "> ",
    ">> ",
    "* ",
    "# ",
    "+ ",
    "= ",
    ": ",
    "; ",
    "|",
    "||",
    "|||",
    "\n",
    "\n\n",
    "\r\n",
    "\t",
    " ",
    "  ",
    "\"",
    "'",
    "//",
    "**",
    "__",
    "--",
    ",,,,",
    "@@",
    "@<",
    ">@",
    "<",
    ">",
    "[[!--",
    "--]]",
    "[!--",
    "--]",
];

#[derive(Debug, Clone, Copy)]
struct MutationRng(u64);

impl MutationRng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        value ^ (value >> 31)
    }

    fn below(&mut self, upper: usize) -> usize {
        if upper <= 1 {
            0
        } else {
            (self.next_u64() % upper as u64) as usize
        }
    }
}

fn corpus_sources() -> &'static [String] {
    static SOURCES: OnceLock<Vec<String>> = OnceLock::new();
    SOURCES.get_or_init(|| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("test");
        let mut paths = Vec::new();
        collect_input_paths(&root, &mut paths);
        paths.sort();
        paths
            .into_iter()
            .filter_map(|path| fs::read_to_string(path).ok())
            .map(|source| {
                let normalized = source.replace("\r\n", "\n");
                normalized
                    .strip_suffix('\n')
                    .unwrap_or(&normalized)
                    .to_owned()
            })
            .filter(|source| !source.is_empty())
            .collect()
    })
}

fn collect_input_paths(dir: &Path, paths: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(dir).expect("read corpus directory");
    for entry in entries {
        let path = entry.expect("read corpus entry").path();
        if path.is_dir() {
            collect_input_paths(&path, paths);
        } else if path.file_name().is_some_and(|name| name == "input.ftml") {
            paths.push(path);
        }
    }
}

fn boundaries(source: &str) -> Vec<usize> {
    let mut positions: Vec<usize> =
        source.char_indices().map(|(offset, _)| offset).collect();
    positions.push(source.len());
    positions
}

fn mutate(mut source: String, rng: &mut MutationRng) -> String {
    let operations = 1 + rng.below(4);
    for _ in 0..operations {
        let positions = boundaries(&source);
        let count = positions.len();
        let choice = rng.below(100);
        if choice < 18 && count > 2 {
            let start = rng.below(count - 1);
            let end = (start + 1 + rng.below(20)).min(count - 1);
            source.replace_range(positions[start]..positions[end], "");
        } else if choice < 45 {
            let fragment = MUTATION_FRAGMENTS[rng.below(MUTATION_FRAGMENTS.len())];
            let at = rng.below(count);
            source.insert_str(positions[at], fragment);
        } else if choice < 60 && count > 2 {
            let start = rng.below(count - 1);
            let end = (start + 1 + rng.below(20)).min(count - 1);
            let fragment = MUTATION_FRAGMENTS[rng.below(MUTATION_FRAGMENTS.len())];
            source.replace_range(positions[start]..positions[end], fragment);
        } else if choice < 70 && count > 2 {
            let start = rng.below(count - 1);
            let end = (start + 1 + rng.below(10)).min(count - 1);
            let reversed: String = source[positions[start]..positions[end]]
                .chars()
                .rev()
                .collect();
            source.replace_range(positions[start]..positions[end], &reversed);
        } else if choice < 84 && count > 1 {
            let at = rng.below(count - 1);
            source.truncate(positions[at]);
        } else {
            let fragment = MUTATION_FRAGMENTS[rng.below(MUTATION_FRAGMENTS.len())];
            let at = rng.below(count);
            let prefix = if rng.below(2) == 0 { "\n" } else { "" };
            let suffix = if rng.below(2) == 0 { "\n" } else { "" };
            source.insert_str(positions[at], &format!("{prefix}{fragment}{suffix}"));
        }
    }
    if source.len() > 1536 {
        let mut end = 1536;
        while !source.is_char_boundary(end) {
            end -= 1;
        }
        source.truncate(end);
    }
    source
}

fn page_info() -> PageInfo<'static> {
    PageInfo {
        page: Cow::Borrowed("corpus-mutation-robustness"),
        category: None,
        site: Cow::Borrowed("sandbox"),
        title: Cow::Borrowed("Corpus mutation robustness"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: Vec::new(),
        language: Cow::Borrowed("en"),
    }
}

fn exercise_pipeline(source: &str) {
    let page_info = page_info();
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
        let mut preprocessed = source.to_owned();
        ftml::preprocess_for_layout(&mut preprocessed, layout);
        let tokenization = ftml::tokenize(&preprocessed);
        let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings);
        let text = TextRender.render(&tree, &page_info, &settings);
        assert!(tree.wikitext_len <= preprocessed.len());
        assert!(html.body.len() <= source.len().saturating_mul(80) + 8192);
        assert!(text.len() <= source.len().saturating_mul(20) + 2048);
    }
}

#[test]
fn corpus_mutation_robustness_pipeline() {
    enable_trace_logging();
    let sources = corpus_sources();
    assert!(sources.len() > 4_000);
    let worker_count = std::thread::available_parallelism()
        .map(|value| value.get())
        .unwrap_or(1)
        .min(8)
        .min(MUTANT_COUNT);
    let next = AtomicUsize::new(0);
    let exercised: usize = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..worker_count)
            .map(|_| {
                scope.spawn(|| {
                    let mut count = 0usize;
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        if index >= MUTANT_COUNT {
                            break;
                        }
                        let mut rng =
                            MutationRng::new(0x5eed_1234_abcd_ef01 ^ index as u64);
                        let seed = &sources[rng.below(sources.len())];
                        let mutant = mutate(seed.clone(), &mut rng);
                        exercise_pipeline(&mutant);
                        count += 1;
                    }
                    count
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("mutation worker panicked"))
            .sum()
    });
    assert_eq!(exercised, MUTANT_COUNT);
}

#[test]
fn branch_corpus_robustness_pipeline() {
    enable_trace_logging();
    let data = include_str!("fixtures/corpus-mutation/branch-corpus.jsonl");
    let sources: Vec<String> = data
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_str(line).expect("branch corpus source"))
        .collect();
    assert!(sources.len() >= 3_000);
    let worker_count = std::thread::available_parallelism()
        .map(|value| value.get())
        .unwrap_or(1)
        .min(8)
        .min(sources.len());
    let next = AtomicUsize::new(0);
    let exercised: usize = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..worker_count)
            .map(|_| {
                scope.spawn(|| {
                    let mut count = 0usize;
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(source) = sources.get(index) else {
                            break;
                        };
                        exercise_pipeline(source);
                        count += 1;
                    }
                    count
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("branch corpus worker panicked"))
            .sum()
    });
    assert_eq!(exercised, sources.len());
}
