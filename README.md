# ftml

A Rust library to parse Wikidot text ("Wikitext") into an abstract syntax tree (AST), with HTML and plain-text renderers.

This repository is Rokurolize's fork of [scpwiki/ftml](https://github.com/scpwiki/ftml). Development and pull requests land here, not upstream.

## Toolchain and build

- **Rust toolchain**: Uses `stable` with `clippy`, `rustfmt`, and `rust-src` in `rust-toolchain.toml` (`edition = "2024"`, `rust-version = "1.95.0"` in `Cargo.toml`; `cargo +nightly fuzz` in `.github/workflows/wikidot-robustness.yml` still uses nightly). On `x86_64-unknown-linux-gnu`, `.cargo/config.toml` configures `clang` with the `mold` linker and pins the local build cache to `target/`.
- **Crate types and targets**: Builds as `["cdylib", "lib"]`, supporting both host targets and `wasm32-unknown-unknown`.
- **Cargo features**: `default = ["html", "mathml"]`. Optional features are `html` (HTML rendering via `lightningcss`), `mathml` (LaTeX-to-MathML rendering via `latex2mathml`, implies `html`), and `test-support`.
- **Profiles**: `[profile.dev]` disables debug info (`debug = false`) to keep local artifacts bounded; use `--profile debugging` when full debug symbols are needed.

## Common commands

- Formatting check: `cargo fmt --check`
- Library unit and corpus tests: `cargo test --lib`
- Integration tests (`autotests = false`, wired through `tests/integration.rs`): `cargo test --test integration`
- Full test suite via nextest (`.config/nextest.toml`): `cargo nextest run --tests`
- Doc tests: `cargo test --doc`
- Clippy: `cargo clippy --all-targets -- -D warnings`
- Fork API documentation: `cargo doc --no-deps`
- Python policy and parity script tests: `python3 -m unittest discover -s scripts -p '*_test.py'`

Examples under `examples/` include `render_html_jsonl`, `dump_json`, `validate_json`, and `corpus_profile`.

## Repository layout

- `src/`: Library implementation (preprocessor, tokenizer, parser, AST, HTML/text renderers, includes, delayed expansion, and WASM bindings).
- `conf/`: Block and module definitions (`blocks.toml`, `modules.toml`) and their schemas.
- `test/`: Staged fixture corpus (`input.ftml`, `tree.json`, `wikidot.html`, `output.html`, `errors.json`, `output.txt`).
- `tests/`: Integration test suite (`tests/integration.rs`) and parity fixtures (`tests/fixtures/`).
- `scripts/`: Verification, parity, lint, and policy-enforcement scripts.
- `verification/`: Formal and live-measured verification artifacts.
- `docs/`: Agent conventions (`docs/agents/`) and development policies (`docs/development/`).

## Documentation and licensing

Upstream API documentation is published on [docs.rs](https://docs.rs/ftml); build documentation for this fork locally with `cargo doc --no-deps`.

Licensed under the GNU Affero General Public License v3.0 or later; see [LICENSE.md](LICENSE.md). Wiki-derived test and verification material under `test/`, `tests/`, and `verification/` is licensed CC BY-SA 3.0 instead; see [`LICENSES/`](LICENSES/).
