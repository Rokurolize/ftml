# ftml

A Rust library to parse Wikidot text ("Wikitext") into an abstract syntax tree (AST), with HTML and plain-text renderers.

This repository is Rokurolize's fork of [scpwiki/ftml](https://github.com/scpwiki/ftml). Development and pull requests land here, not upstream.

## Using ftml from another project

Requires Rust 1.95 or later. The `ftml` crate on crates.io is the upstream version; depend on this fork through Git. Your project's `Cargo.lock` pins the commit, and `cargo update -p ftml` moves it forward.

### Rust

```sh
cargo add ftml --git https://github.com/Rokurolize/ftml --branch main
```

```rust
fn render_wikidot(source: &str) -> ftml::render::html::HtmlOutput {
    use ftml::data::{PageInfo, ScoreValue};
    use ftml::layout::Layout;
    use ftml::render::{Render, html::HtmlRender};
    use ftml::settings::{WikitextMode, WikitextSettings};

    let page_info = PageInfo {
        page: "preview".into(),
        category: None,
        site: "preview".into(),
        title: "Preview".into(),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: vec![],
        language: "en".into(),
    };
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    let mut text = source.to_owned();
    ftml::preprocess_for_layout(&mut text, settings.layout);
    let tokens = ftml::tokenize(&text);
    let (tree, _errors) = ftml::parse(&tokens, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings)
}

let output = render_wikidot("**Hello**, //world//!");

assert_eq!(output.body, "<p><strong>Hello</strong>, <em>world</em>!</p>");
```

Use `preprocess_for_layout`, not `preprocess`, for Wikidot text: the latter always applies the Wikijump rules. For plain text, render with `ftml::render::text::TextRender` instead.

### Other languages, through a command

The `render_html_jsonl` example reads one JSON object per line on standard input and writes one result per line, in the same order. Run this in a checkout of this repository:

```sh
cargo build --locked --profile probe --example render_html_jsonl

echo '{"schema":"wikijump_syntax_differential.syntax_case.v1","case_id":"1","title":"","source":"**Hello**, //world//!"}' \
  | target/probe/examples/render_html_jsonl --html-only
```

```json
{"case_id":"1","html":"<p><strong>Hello</strong>, <em>world</em>!</p>"}
```

The binary needs no other files from the checkout, so it can be copied into your project. Input that cannot be read produces a row with `error` and no `html`, while the exit status stays 0. Without `--html-only`, rows also carry `text` and `parse_errors`. Styles from `[[module CSS]]` are not returned; use the library if you need them. The optional input fields are those of `SyntaxCase` in [`examples/render_html_jsonl.rs`](examples/render_html_jsonl.rs).

### JavaScript, through WebAssembly

This crate is not a `cdylib`, so running `wasm-pack` on it directly fails. Create a library crate with the dependency above, set `crate-type = ["cdylib"]` under `[lib]`, put `pub use ftml::wasm::*;` in its `src/lib.rs`, and run `wasm-pack build --target web` (or `nodejs`) there. The exported functions follow the same steps as the Rust example, except that `preprocess` only applies the Wikijump rules, so Wikidot text can render differently from the other two routes.

### What the caller handles

- **Untrusted text:** ftml reproduces what Wikidot permits, including iframes and author CSS, and is not a sanitizer. Isolate the output, for example in a sandboxed iframe.
- **Page around the output:** `output.body` is a fragment. Add `output.styles` yourself, and supply the site's theme CSS and scripts; ftml ships neither. `output.resource_requirements` lists elements that need a script, such as tab views.
- **Site content:** `[[include]]` stays literal unless you run `ftml::include` with your own `Includer` before preprocessing. `[[html]]` renders as an iframe pointing to a URL you must serve from `tree.html_blocks`. Modules that query the site, such as `ListPages`, are not executed.
- **Links and users:** Pages are assumed to exist, and links and images may be site-relative (`/some-page`, `/local--files/...`). `HtmlRender::render_with_resolvers` accepts your own page and user lookups.

## Documentation and licensing

Upstream API documentation is published on [docs.rs](https://docs.rs/ftml); build documentation for this fork locally with `cargo doc --no-deps`.

Licensed under the GNU Affero General Public License v3.0 or later; see [LICENSE.md](LICENSE.md). Wiki-derived test and verification material under `test/`, `tests/`, and `verification/` is licensed CC BY-SA 3.0 instead; see [`LICENSES/`](LICENSES/).
