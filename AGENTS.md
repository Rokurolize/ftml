# FTML

## Where work goes

Develop and open PRs on `Rokurolize/ftml` (`gh pr create --repo Rokurolize/ftml`); `scpwiki/ftml` is read-only reference.

## Architecture and workspace

- Four-crate Cargo workspace (`Cargo.toml`, `edition = "2024"`, `rust-version = "1.95.0"`, `stable` in `rust-toolchain.toml` with `clippy`, `rustfmt`, `rust-src` (`cargo +nightly fuzz` in `.github/workflows/wikidot-robustness.yml` still uses nightly); features `default = ["html", "mathml"]`, `html`, `mathml`, `test-support`; also targets `wasm32-unknown-unknown`; workspace lints set `unsafe_code = "forbid"` and `missing_debug_implementations = "deny"`).
- **Workspace crate boundaries:** `crates/ftml-core/` owns core data types, layout, settings, work accounting, UTF-16 indexing, and Wikidot code/raw-escape helpers (no parser or renderer dependencies); `crates/ftml-includes/` owns Wikidot include grammar (`grammar.pest`), parsing, and expansion (depends only on `ftml-core`); `crates/ftml-render/` owns standalone HTML, CSS (`lightningcss`), MathML (`latex2mathml`), and syntax-highlighting helpers; the root `ftml` crate (`src/`) is the public facade containing `src/preproc/`, `src/tokenizer.rs`, `src/parsing/`, `src/tree/`, `src/render/`, `src/wasm/`, and re-exports.
- FTML owns deterministic parsing and rendering primitives; site/page DB, actor, URL arguments, query, import state, file service, permissions, and browser runtime belong in Wikijump or another caller.
- Live Wikidot saved-page bytes and provenance-backed corpus pins outrank assumptions, PagePreview-only verdicts (provisional, notably for `[[iftags]]`), and local Wikijump output. Wikidot inline nesting follows Text_Wiki pairing then libtidy's inline stack; corpus fixtures split parse (`tree.json`) from layout-specific render (`wikidot.html`, `output.html`). See `README.md` and nearby fixtures.

## Content licensing

- `test/`, `tests/`, and `verification/` contain SCP Foundation / SCP-JP derived material under CC BY-SA 3.0 (not project AGPL), with attribution in [`LICENSES/ATTRIBUTION-test-corpus.md`](LICENSES/ATTRIBUTION-test-corpus.md), [`LICENSES/ATTRIBUTION-test-corpus.json`](LICENSES/ATTRIBUTION-test-corpus.json) (enforced by `scripts/check_agent_text.py` for `test/harvest-*`), [`tests/ATTRIBUTION.md`](tests/ATTRIBUTION.md), and [`verification/ATTRIBUTION.md`](verification/ATTRIBUTION.md).
- Keep attribution intact and update it in the same change as any new wiki-derived material; never commit bulk verbatim wiki page sources.

## Development

- **Scoped search:** Never search from `~` or `/home/roku` (large translation corpus, worktrees, build trees). Root searches in the task directory with `git ls-files` and `rg`; if `find` is unavoidable, prune `~/src/Rokurolize/scp-wiki-translation`, `target/`, `node_modules/`, and `.git/`.
- **Invariants & state:** Keep `size_of::<Element<'static>>() <= 160` (asserted in `src/tree/element/object.rs`; box large payloads rather than inflating `Element`), keep all `&str` slicing UTF-8 safe (`is_char_boundary` or char-based indexing — never slice at raw byte offsets across Unicode/CJK text), respect workspace crate boundaries, prefer simple local invariants, split overgrown modules, use RAII scope guards when mutating parser state so early `?`/`Err` returns never leak state, and clean up temporary branches, worktrees, and build artifacts.
- **Tests & pins:** Check existing tests/helpers first and add positive/negative regressions. Pin live-confirmed behavior once as a corpus fixture (no duplicate per-shape Rust test) and check existing pins/captures before probing live; revert unrelated `FTML_UPDATE_TESTS=1` (`rel="noopener"`) rewrites before committing.
- **Cargo targets:** Use the canonical `target/` directory and `CARGO_INCREMENTAL=0` for one-shot CI; `scripts/check_cargo_target_policy.py` enforces the mechanical invariants and `docs/development/cargo-target-policy.md` owns the policy.
- **Worktree slots and CI workflows:** See `.claude/skills/ftml-workflow/SKILL.md`.

## Style, comments, docs, and prose

- **Comments:** No explanatory comments or commented-out code (CI-enforced; encode intent in code, types, assertions, or tests). Keep only bare externally imposed constraints (with issue/RFC link), deliberate external quirks, public-API doc comments, license headers, or comments on faulty lint rules; delete non-conforming comments when touched.
- **Coverage honesty:** In `cargo-llvm-cov` line reports, a `0`-hit closing brace `}` on a multiline `if` without `else` measures an unexecuted `false`/fallthrough branch (see https://github.com/rust-lang/rust/issues/79649), not disposable noise; cover reachable `false` branches with real tests, collapse redundant double-matches into single-pass `if let` or typed helpers, keep test-only helpers in `src/**/tests.rs` or `crates/**/tests.rs` instead of inline `#[cfg(test)]` modules when they distort production diffs, and never strip `}` from coverage reports or rewrite control flow into `let _ = (...).then(...)`, `.transpose()?.map(|_| ())`, `.last_mut().into_iter().for_each(...)`, labeled loops, or needless `else { unreachable!() }` (CI-enforced by `scripts/check_agent_text.py`).
- **Docs & ADRs:** Do not add ADRs or new doc files (only legal, attribution, skill, and PR-template exceptions); record decisions in code, tests, PRs/issues, or external notes.
- **Unwrapped prose:** Write each paragraph as one unwrapped line in PR/issue bodies, comments, commit bodies, and Markdown (lists, code blocks, and tables keep their own structure).

## Code Review Rules

- Observable Wikidot behavior is the compatibility spec for `Layout::Wikidot`, including malformed inputs, failure shapes, and insecure/obsolete quirks (never park a diff as "pathological on both sides"; determine live's rule from evidence and reproduce it).
- Treat HTTP resources, URL schemes, link attributes (`noopener`), escaping, and sanitization as parity questions first: verify live behavior, reproduce what Wikidot permits, and place discretionary security controls at the caller's deployment, network, privilege, or isolation boundary.
- Accept a deliberate divergence only when reproducing live behavior violates an explicit deployment boundary or creates materially greater capability than Wikidot exposes (FTML-introduced exposure remains an ordinary defect); document the evidence, reason, and containment boundary rather than citing generic "best practice".

## Validation and delivery

- **Fast local loop:** Run `./scripts/fast_check.sh --quick` (runs `cargo fmt --check`, `scripts/check_agent_text.py`, `scripts/check_cargo_target_policy.py`, `cargo test --lib`, and `cargo clippy --lib --tests -- -D warnings` with `mold` auto-configured via `RUSTFLAGS`); pass `--filter <prefix>` (repeatable) to scope AST fixture tests via `FTML_ONLY_TESTS`, `--nextest` for nextest, or omit `--quick` for `--all-targets` clippy.
- **Targeted & full test commands:** Because `Cargo.toml` sets `autotests = false`, run focused suites with `cargo test --test parity <name>` (`tests/parity.rs`), `cargo test --test integration <name>` (`tests/integration.rs`), `cargo test --lib <name>`, or per-crate `cargo test -p ftml-core` / `-p ftml-includes` / `-p ftml-render`. Run the full suite with `cargo nextest run --tests --no-fail-fast` (`.config/nextest.toml`: 15s default, 90s corpus overrides, `cpu-heavy` group cap, default profile excludes quarantined adversarial perf tests) + `cargo test --doc`, plus `cargo clippy --all-targets -- -D warnings` and `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps`; pass `RUSTFLAGS="-C link-arg=-fuse-ld=mold"` on manual runs for fast linking.
- **Differential & parity checks:** See `.claude/skills/ftml-wikidot-parity/SKILL.md`.
- **PR sections:** Every PR body needs `## Validation` (with at least one `- ` bullet); PRs touching `src/{parsing,render,tree,preproc}/` also need `## Behavior Impact` (citing `` `fixture-regression` ``, `` `non-impact` ``, or `` `parity-evidence` `` when no `test/`/`tests/`/`verification/` files change) for `scripts/check_pr_evidence.py`.

## Agent skills

- Issue tracker (`gh` CLI): `docs/agents/issue-tracker.md`; default five triage labels: `docs/agents/triage-labels.md`; single-context domain docs: `docs/agents/domain.md`.
- Agents run builds and tests autonomously in their own worktrees without approval.
