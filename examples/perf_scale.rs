/*
 * examples/perf_scale.rs
 *
 * ftml - Library to parse Wikidot text
 * Copyright (C) 2019-2026 Wikijump Team
 *
 * This program is free software: you can redistribute it and/or modify
 * it under the terms of the GNU Affero General Public License as published
 * by the Free Software Foundation, either version 3 of the License, or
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

use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::Render;
use ftml::render::html::HtmlRender;
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;
use std::hint::black_box;
use std::time::{Duration, Instant};

fn hash_bytes(bytes: &[u8], mut hash: u64) -> u64 {
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

const FIXTURES: &[&str] = &[
    "test/align/basic/input.ftml",
    "test/anchor/basic/input.ftml",
    "test/audio/basic/input.ftml",
    "test/blockquote/native/input.ftml",
    "test/bold/native/input.ftml",
    "test/checkbox/basic/input.ftml",
    "test/code/basic/input.ftml",
    "test/collapsible/basic/input.ftml",
    "test/color/basic/input.ftml",
    "test/date/matrix/input.ftml",
    "test/definition-list/basic/input.ftml",
    "test/div/basic/input.ftml",
    "test/embed/basic/input.ftml",
    "test/footnote/basic/input.ftml",
    "test/heading/basic/input.ftml",
    "test/html/basic/input.ftml",
    "test/iframe/basic/input.ftml",
    "test/image/basic/input.ftml",
    "test/italics/block/input.ftml",
    "test/line-breaks/basic/input.ftml",
    "test/link/single/input.ftml",
    "test/link/triple/input.ftml",
    "test/list/block/input.ftml",
    "test/list/native/input.ftml",
    "test/math/block/input.ftml",
    "test/math/inline/input.ftml",
    "test/misc/bibliography/input.ftml",
    "test/misc/char/input.ftml",
    "test/misc/clear-float/input.ftml",
    "test/misc/email/input.ftml",
    "test/misc/hr/input.ftml",
    "test/module/css/input.ftml",
    "test/module/rate/input.ftml",
    "test/monospace/basic/input.ftml",
    "test/paragraph/basic/input.ftml",
    "test/raw/basic/input.ftml",
    "test/raw/block/input.ftml",
    "test/ruby/basic/input.ftml",
    "test/span/basic/input.ftml",
    "test/table/advanced/input.ftml",
    "test/table/simple/input.ftml",
    "test/tabview/basic/input.ftml",
    "test/toc/basic/input.ftml",
    "test/user/basic/input.ftml",
    "test/video/basic/input.ftml",
];

fn page_info() -> PageInfo<'static> {
    PageInfo {
        page: Cow::Borrowed("performance-baseline"),
        category: Some(Cow::Borrowed("bench")),
        site: Cow::Borrowed("sandbox"),
        title: Cow::Borrowed("Performance Baseline"),
        alt_title: Some(Cow::Borrowed("FTML Bench")),
        score: ScoreValue::Integer(42),
        tags: vec![Cow::Borrowed("bench")],
        language: Cow::Borrowed("en"),
    }
}

fn kitchen_seed() -> String {
    let mut out = String::new();
    for path in FIXTURES {
        out.push_str("\n\n[[!-- fixture: ");
        out.push_str(path);
        out.push_str(" --]]\n");
        out.push_str(
            &std::fs::read_to_string(path).expect("fixture input should be readable"),
        );
        out.push('\n');
    }
    out
}

fn plaintext_seed() -> &'static str {
    "This is a plain text paragraph with ordinary words, punctuation, numbers 1234567890, and no intentional FTML markup. It exercises preprocessing, token scanning, paragraph handling, escaping, and HTML string output without table, module, CSS, date, or math syntax.\n\n"
}

fn rss_current_kib() -> Option<usize> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|line| {
            line.strip_prefix("VmRSS:")
                .and_then(|value| value.split_whitespace().next())
                .and_then(|value| value.parse().ok())
        })
}

fn source(corpus: &str, repeats: usize) -> String {
    let seed = match corpus {
        "kitchen" => kitchen_seed(),
        "plain" => plaintext_seed().to_owned(),
        other => panic!("unknown corpus {other}"),
    };
    seed.repeat(repeats)
}

fn rss_highwater_kib() -> Option<usize> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|line| {
            line.strip_prefix("VmHWM:")
                .and_then(|value| value.split_whitespace().next())
                .and_then(|value| value.parse().ok())
        })
}

fn main() {
    let corpus = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "kitchen".to_owned());
    let repeats: usize = std::env::args()
        .nth(2)
        .and_then(|value| value.parse().ok())
        .unwrap_or(1);
    let iterations: usize = std::env::args()
        .nth(3)
        .and_then(|value| value.parse().ok())
        .unwrap_or(3);
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let info = page_info();
    let mut text = source(&corpus, repeats);
    let hwm_start = rss_highwater_kib();
    let started = Instant::now();
    ftml::preprocess(&mut text);
    let preprocess = started.elapsed();
    let hwm_preprocess = rss_highwater_kib();
    let started = Instant::now();
    let tokens = ftml::tokenize(&text);
    let tokenize = started.elapsed();
    let token_bytes = std::mem::size_of_val(tokens.tokens());
    let hwm_tokenize = rss_highwater_kib();
    let rss_tokenize = rss_current_kib();

    let mut parse = Duration::MAX;
    let mut render = Duration::MAX;
    let mut output_len = 0usize;
    let mut output_body_len = 0usize;
    let mut output_body_capacity = 0usize;
    let mut output_hash = 0xcbf29ce484222325u64;
    let mut hwm_parse = None;
    let mut rss_parse = None;
    let mut hwm_render = None;
    let mut rss_render = None;
    let token_count = tokens.tokens().len();
    let owned_parse = std::env::var_os("FTML_PERF_OWNED_PARSE").is_some();
    let (tree, errors) = if owned_parse {
        let started = Instant::now();
        let outcome: (ftml::tree::SyntaxTree<'_>, Vec<ftml::parsing::ParseError>) =
            ftml::parse_owned(black_box(tokens), &info, &settings).into();
        parse = parse.min(started.elapsed());
        hwm_parse = rss_highwater_kib();
        rss_parse = rss_current_kib();
        outcome
    } else {
        let mut parsed = None;
        for iteration in 0..iterations.max(1) {
            let started = Instant::now();
            let outcome: (ftml::tree::SyntaxTree<'_>, Vec<ftml::parsing::ParseError>) =
                ftml::parse(black_box(&tokens), &info, &settings).into();
            parse = parse.min(started.elapsed());
            if iteration == 0 {
                hwm_parse = rss_highwater_kib();
                rss_parse = rss_current_kib();
            }
            if parsed.is_none() {
                parsed = Some(outcome);
            }
        }
        if std::env::var_os("FTML_PERF_KEEP_TOKENS").is_none() {
            drop(tokens);
        }
        parsed.expect("at least one parse iteration runs")
    };
    let element_len = tree.elements.len() + errors.len();
    let render_iterations = iterations.max(1);
    let owned_render = std::env::var_os("FTML_PERF_BORROWED_RENDER").is_none();
    let mut tree = Some(tree);
    for iteration in 0..render_iterations {
        let started = Instant::now();
        let output = if owned_render && iteration + 1 == render_iterations {
            HtmlRender.render_owned(
                black_box(tree.take().expect("tree remains before final render")),
                &info,
                &settings,
            )
        } else {
            HtmlRender.render(
                black_box(tree.as_ref().expect("tree remains")),
                &info,
                &settings,
            )
        };
        render = render.min(started.elapsed());
        if iteration == 0 {
            hwm_render = rss_highwater_kib();
            rss_render = rss_current_kib();
        }
        output_len = output.body.len() + output.styles.len() + output.meta.len();
        if iteration == 0 {
            output_body_len = output.body.len();
            output_body_capacity = output.body.capacity();
        }
        output_hash = hash_bytes(output.body.as_bytes(), 0xcbf29ce484222325);
        for style in &output.styles {
            output_hash = hash_bytes(style.as_bytes(), output_hash);
        }
        output_hash = hash_bytes(format!("{:?}", output.meta).as_bytes(), output_hash);
        if iteration == 0
            && let Some(path) = std::env::var_os("FTML_PERF_DUMP")
        {
            let mut bytes = Vec::new();
            bytes.extend_from_slice(output.body.as_bytes());
            bytes.extend_from_slice(b"\n---STYLES---\n");
            for style in &output.styles {
                bytes.extend_from_slice(style.as_bytes());
                bytes.push(b'\n');
            }
            bytes.extend_from_slice(b"\n---META---\n");
            bytes.extend_from_slice(format!("{:?}", output.meta).as_bytes());
            std::fs::write(path, bytes).expect("dump output");
        }
    }

    println!(
        "corpus={corpus} repeats={repeats} bytes={} tokens={} token_bytes={} preprocess_ms={:.3} tokenize_ms={:.3} parse_min_ms={:.3} render_min_ms={:.3} elements_plus_errors={element_len} render_owned={owned_render} output_len={output_len} output_body_len={output_body_len} output_body_capacity={output_body_capacity} output_hash={output_hash:016x} hwm_start_kib={hwm_start:?} hwm_preprocess_kib={hwm_preprocess:?} hwm_tokenize_kib={hwm_tokenize:?} rss_tokenize_kib={rss_tokenize:?} hwm_parse_kib={hwm_parse:?} rss_parse_kib={rss_parse:?} hwm_render_kib={hwm_render:?} rss_render_kib={rss_render:?} vmhwm_kib={} vmrss_kib={}",
        text.len(),
        token_count,
        token_bytes,
        preprocess.as_secs_f64() * 1000.0,
        tokenize.as_secs_f64() * 1000.0,
        parse.as_secs_f64() * 1000.0,
        render.as_secs_f64() * 1000.0,
        rss_highwater_kib().unwrap_or(0),
        rss_current_kib().unwrap_or(0),
    );
}
