# FTML

## Where work goes

Develop and open PRs on `Rokurolize/ftml` (`gh pr create --repo Rokurolize/ftml`); `scpwiki/ftml` is read-only reference.

## Product and documentation

- Single Cargo package (`edition = "2024"`, `rust-version = "1.95.0"`, `rust-toolchain.toml` pinned to `nightly` with `clippy`, `rustfmt`, `rust-src`; features `default = ["html", "mathml"]`, `html`, `mathml`, `test-support`; host `x86_64-unknown-linux-gnu` uses `clang` + `mold` in `.cargo/config.toml`; also targets `wasm32-unknown-unknown`). See `README.md`, `Cargo.toml`, and nearby fixtures.
- FTML owns deterministic parsing and rendering primitives; site/page DB, actor, URL arguments, query, import state, file service, permissions, and browser runtime belong in Wikijump or another caller.
- Live Wikidot saved-page bytes and provenance-backed corpus pins outrank assumptions, PagePreview-only verdicts (provisional, notably for `[[iftags]]`), and local Wikijump output. Wikidot inline nesting follows Text_Wiki pairing then libtidy's inline stack; corpus fixtures split parse (`tree.json`) from layout-specific render (`wikidot.html`, `output.html`).

## Content licensing

- `test/`, `tests/`, and `verification/` contain SCP Foundation / SCP-JP derived material under CC BY-SA 3.0 (not project AGPL), with attribution in [`LICENSES/ATTRIBUTION-test-corpus.md`](LICENSES/ATTRIBUTION-test-corpus.md), [`LICENSES/ATTRIBUTION-test-corpus.json`](LICENSES/ATTRIBUTION-test-corpus.json) (enforced by `scripts/check_agent_text.py` for `test/harvest-*`), [`tests/ATTRIBUTION.md`](tests/ATTRIBUTION.md), and [`verification/ATTRIBUTION.md`](verification/ATTRIBUTION.md).
- Keep attribution intact and update it in the same change as any new wiki-derived material; never commit bulk verbatim wiki page sources.

## Development

- **Scoped search:** Never search from `~` or `/home/roku` (large translation corpus, worktrees, build trees). Root searches in the task directory with `git ls-files` and `rg`; if `find` is unavoidable, prune `~/src/Rokurolize/scp-wiki-translation`, `target/`, `node_modules/`, and `.git/`.
- **Tests & pins:** Check existing tests/helpers first and add positive/negative regressions. Pin live-confirmed behavior once as a corpus fixture (no duplicate per-shape Rust test) and check existing pins/captures before probing live. Revert unrelated `FTML_UPDATE_TESTS=1` (`rel="noopener"`) rewrites before committing.
- **Structure & state:** Prefer simple local invariants, split overgrown modules, use RAII scope guards when mutating parser state so early `?`/`Err` returns never leak state, and clean up temporary branches, worktrees, and build artifacts.
- **Cargo targets:** Use canonical `target/` (`[profile.dev]` sets `debug = false`; `--profile debugging` for full symbols) and `CARGO_INCREMENTAL=0` for one-shot CI (`scripts/check_cargo_target_policy.py`, `docs/development/cargo-target-policy.md`).
- **Worktrees & shared caches:** Create isolated slots with `scripts/worktree_slot.sh create <slot> <branch>`, run `eval "$(scripts/worktree_slot.sh env <slot>)"` (keeps canonical in-worktree `target/` while sharing compiled dependencies via `RUSTC_WRAPPER=sccache` against host `sccache.service` — never copy `target/` across worktrees), iterate locally with `./scripts/fast_check.sh --quick`, and remove finished slots with `scripts/worktree_slot.sh clean <slot>`.

## Style, comments, docs, and prose

- **Comments:** No explanatory comments or commented-out code (CI-enforced; encode intent in code, types, assertions, or tests). Keep only bare externally imposed constraints (with issue/RFC link), deliberate external quirks, public-API doc comments, license headers, or comments on faulty lint rules; delete non-conforming comments when touched.
- **Docs & ADRs:** Do not add ADRs or new doc files (only legal, attribution, and skill-manifest exceptions); record decisions in code, tests, PRs/issues, or external notes.
- **Unwrapped prose:** Write each paragraph as one unwrapped line in PR/issue bodies, comments, commit bodies, and Markdown (lists, code blocks, and tables keep their own structure).

## Code Review Rules

- Observable Wikidot behavior is the compatibility spec for `Layout::Wikidot`, including malformed inputs, failure shapes, and insecure/obsolete quirks (never park a diff as "pathological on both sides"; determine live's rule from evidence and reproduce it).
- Treat HTTP resources, URL schemes, link attributes (`noopener`), escaping, and sanitization as parity questions first: verify live behavior, reproduce what Wikidot permits, and place discretionary security controls at the caller's deployment, network, privilege, or isolation boundary.
- Accept a deliberate divergence only when reproducing live behavior violates an explicit deployment boundary or creates materially greater capability than Wikidot exposes (FTML-introduced exposure remains an ordinary defect); document the evidence, reason, and containment boundary rather than citing generic "best practice".

## Validation and delivery

- **Local checks:** Validate proportionally with `cargo fmt --check`, focused `cargo test --lib` / `cargo test --test integration` (`autotests = false` via `tests/integration.rs`), `cargo nextest run --tests` (`.config/nextest.toml`: 15s default, 90s corpus overrides) + `cargo test --doc`, and `cargo clippy --all-targets -- -D warnings` (do not override `RUSTFLAGS` or you clobber `mold` in `.cargo/config.toml`).
- **CI workflows:** `.github/workflows/fmt.yml` enforces `cargo fmt --check`, `scripts/check_agent_text.py`, `scripts/check_pr_evidence.py`, `scripts/check_cargo_target_policy.py`, `scripts/check_parity_metadata.py`, `scripts/check_workflow_concurrency_test.py`, and path-selected checks (`select_verification_checks.py` / `run_selected_verification.py`); nightly/manual workflows cover `test.yml`, `wikidot-robustness.yml`, `wikidot-live-rotation.yml`, and `wikidot-mutation.yml`.
- **Differential & parity checks:** For `src/preproc/` or `src/parsing/`, run the offline `snapshot-133+` PHP-reference differential check when local tooling/corpus is available, recording the FTML commit and snapshot tag in the PR note; never commit PHP output without a live or corpus-backed Wikidot pin. Check post-Tidy (`libtidy_wikidot.so`) alongside raw `php_post_expand.php` before trusting PHP-only diffs or deleting empty-element normalizers, add repeated-construct + post-expansion regressions for comment/include/iftags fixes, and wrap `target/debug/examples/render_html_jsonl` (`examples/render_html_jsonl.rs`), `scripts/wikidot_parity.py`, and `scripts/audit_corpus_live.py` in `timeout 5`.
- **PR sections:** Every PR body needs `## Validation` (with at least one `- ` bullet); PRs touching `src/{parsing,render,tree,includes,preproc}/` also need `## Behavior Impact` (citing `` `fixture-regression` ``, `` `non-impact` ``, or `` `parity-evidence` `` when no `test/`/`tests/`/`verification/` files change) for `scripts/check_pr_evidence.py`.

## Agent skills

- Issue tracker (`gh` CLI): `docs/agents/issue-tracker.md`; default five triage labels: `docs/agents/triage-labels.md`; single-context domain docs: `docs/agents/domain.md`.
- Agents run builds and tests autonomously in their own worktrees without approval.
