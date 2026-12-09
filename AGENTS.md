# FTML

## Where work goes

Development happens on this fork, `Rokurolize/ftml`. Open pull requests against this repository and name it explicitly (`gh pr create --repo Rokurolize/ftml`). The upstream `scpwiki/ftml` serves as a reference; pull requests and pushes go to the fork.

## Product and documentation

- `README.md`, `Cargo.toml`, `rust-toolchain.toml`, and nearby parser/render fixtures.
- FTML is a single Cargo package (`edition = "2024"`, `rust-version = "1.95.0"`, `rust-toolchain.toml` pinned to `nightly` with `clippy`, `rustfmt`, and `rust-src`). Features are `default = ["html", "mathml"]`, `html`, `mathml`, and `test-support`; targets include host (`x86_64-unknown-linux-gnu` uses `clang` + `mold` in `.cargo/config.toml`) and `wasm32-unknown-unknown`.
- FTML provides deterministic parsing and rendering primitives. Behavior requiring a site, page database, actor, URL arguments, query, import state, file service, permissions, or browser runtime belongs in Wikijump or another caller.
- For Wikidot compatibility, live Wikidot evidence and provenance-backed corpus examples outrank assumptions and local Wikijump output.
- Wikidot's inline nesting is Text_Wiki pairing followed by libtidy's inline stack. Reason from those rules before inferring a quirk from captures, and pin only live bytes.
- Corpus expectations are staged: `tree.json` records the parse tree only; rendering is judged from `wikidot.html` and `output.html`. Some constructs exist in only one layout (Wikijump-native blocks render literally in the Wikidot layout); judge each construct in the layout where it exists.
- Evidence from Wikidot's PagePreview route can differ from saved pages, notably for `[[iftags]]` gate evaluation; treat PagePreview-only verdicts as provisional until a saved page confirms them.

## Content licensing

- The fixture corpus in `test/`, page-derived data in `tests/`, and live-measured evidence in `verification/` are derived from SCP Foundation wiki and SCP-JP wiki pages and are licensed CC BY-SA 3.0, not under the project AGPL. Attribution lives in [`LICENSES/ATTRIBUTION-test-corpus.md`](LICENSES/ATTRIBUTION-test-corpus.md), [`LICENSES/ATTRIBUTION-test-corpus.json`](LICENSES/ATTRIBUTION-test-corpus.json) (enforced by `scripts/check_agent_text.py` for `test/harvest-*`), [`tests/ATTRIBUTION.md`](tests/ATTRIBUTION.md), and [`verification/ATTRIBUTION.md`](verification/ATTRIBUTION.md); keep it intact when editing those areas, and share-alike applies to the material.
- Do not commit bulk verbatim wiki content (such as full page sources) to this repository; it is managed outside version control.
- New wiki-derived material is added only together with the attribution update that covers it.

## Development

- Never run an unbounded search rooted at the home directory (`find /home/roku`, `find ~`, or a recursive `rg` / `grep` started from `~`). The home directory holds very large trees - the SCP Wiki translation corpus at `~/src/Rokurolize/scp-wiki-translation`, other checkouts and worktrees, and build output - so a casual home-wide search can run for minutes, time out, and load the machine. Start every search from the specific repository or directory the task concerns, state the starting point and exclusions first, list files inside a repository with `git ls-files`, and search contents with `rg`. When `find` is unavoidable, prune heavy trees explicitly: at minimum the translation corpus (unless it is the task target), and any `target/`, `node_modules/`, and `.git/` directory.
- Search existing tests and helpers before adding parser or renderer behavior. Add focused positive and negative regression fixtures for changed syntax.
- A behavior confirmed against live Wikidot is pinned once, as a corpus fixture whose directory and input carry the intent; do not duplicate the same shape as a per-shape Rust test. Adjudicate a suspected divergence against existing pins and frozen parity captures before probing live.
- `FTML_UPDATE_TESTS=1` rewrites unrelated fixtures (a known `rel="noopener"` drift); revert every rewrite outside the fixtures the change owns before committing.
- Prefer simple local invariants over one-off abstraction. Split large modules when their responsibilities no longer fit clearly in one place.
- Remove task-owned branches, worktrees, target directories, and build artifacts when they are no longer useful.
- Cargo targets: use the canonical `target/` for normal development (`[profile.dev]` sets `debug = false`; use `--profile debugging` for full debug symbols) and `CARGO_INCREMENTAL=0` for one-shot CI; `scripts/check_cargo_target_policy.py` enforces the mechanical invariants. Read `docs/development/cargo-target-policy.md` before changing candidate identity or cleanup behavior.
- Use an RAII scope guard (or guaranteed exit restoration) whenever a parser rule mutates parser state so early `?` or `Err` returns never leak state.

## Comments in code

- Do not add explanatory comments. High-confidence forbidden shapes are enforced in CI; beyond that lint, write the code, assertion, or log string so it says the thing itself, and delete commented-out code. Encode constraints in types, runtime checks, tests, or lints before recording them in prose.
- Keep a comment only when it states a bare externally imposed constraint (with an issue or RFC link when that explains it) or measured behavior that looks wrong but is deliberate because it is imposed from outside. Surprise at this codebase's own behavior belongs in a test or type, not a comment.
- Public-API doc comments and legal or license headers are kept. A lint suppression carries a comment only when the suppressed rule itself is faulty; otherwise fix the code. When a diff touches older comments that fail this standard, remove them in the same change.

## Decisions and documentation

- Do not add architecture decision records or documentation files. New-file lint allows legal, attribution, and skill-manifest exceptions; everything else belongs in code, types, tests, the carrying PR or issue, or working notes outside the repository.

## Writing prose

- Do not hard-wrap prose in pull-request or issue bodies, comments, commit-message bodies, or Markdown documents. CI checks adjacent prose lines; write each paragraph as one line and let the renderer wrap it, while lists, code blocks, and tables keep their own structure.

## Code Review Rules

- Treat observable Wikidot behavior as the compatibility specification for `Layout::Wikidot` even when that behavior is insecure, unsafe, obsolete, or contrary to modern web best practices. A review objection based only on modern hardening is not a compatibility justification.
- For security-sensitive behavior, first establish what Wikidot actually does from live evidence or provenance-backed observations. When Wikidot demonstrably permits the behavior, the default compatibility disposition is to reproduce it and document the concern rather than silently harden the renderer or parser.
- Put discretionary security controls at the caller's deployment, network, privilege, or isolation boundary when possible instead of changing Wikidot-visible parsing or rendering semantics. Review FTML's Wikidot layout as a local compatibility component, not as a public Internet security boundary by default.
- Accept a deliberate divergence from evidenced Wikidot behavior only when reproducing it would violate an explicit deployment boundary or create a materially greater capability than Wikidot itself exposes. Record the evidence, the reason for divergence, and the containment boundary instead of appealing generically to "security" or "best practice".
- Treat HTTP resources, URL schemes, link attributes such as `noopener`, escaping, sanitization, and similarly security-relevant output as parity questions first: if Wikidot preserves or omits something observably, match that behavior unless the preceding divergence rule applies.
- Distinguish faithful reproduction of a Wikidot weakness from a vulnerability introduced by FTML. New capability or exposure that Wikidot does not exhibit remains an ordinary defect and should be reviewed as such.
- Compatibility covers malformed-input behavior and failure shapes too: a divergence is not excused because live's output looks broken, and it is never parked as "pathological on both sides". When live's underlying rule is not yet known, determine it from evidence and then reproduce it.

## Validation and delivery

- Choose validation in proportion to the changed surface. Typical commands are `cargo fmt --check`, focused `cargo test --lib` or `cargo test --test integration` (`autotests = false` wires integration tests through `tests/integration.rs`), `cargo nextest run --tests` (configured in `.config/nextest.toml` with a 15s per-test timeout and 90s overrides for corpus-scale tests) plus `cargo test --doc` for full-suite runs, and `cargo clippy --all-targets -- -D warnings` (avoid overriding `RUSTFLAGS`, which clobbers the `mold` linker flag in `.cargo/config.toml`).
- Per-PR CI (`.github/workflows/fmt.yml`) enforces `cargo fmt --check`, `scripts/check_agent_text.py`, `scripts/check_pr_evidence.py`, `scripts/check_cargo_target_policy.py`, `scripts/check_parity_metadata.py`, `scripts/check_workflow_concurrency_test.py`, and path-selected formal checks (`scripts/select_verification_checks.py` and `scripts/run_selected_verification.py`). Nightly/manual workflows run the informational full test suite, `cargo doc --no-deps`, and release-tier Clippy (`.github/workflows/test.yml`), plus robustness/fuzzing (`.github/workflows/wikidot-robustness.yml`), live parity rotation (`.github/workflows/wikidot-live-rotation.yml`), and targeted mutation testing (`.github/workflows/wikidot-mutation.yml`).
- For PRs touching `src/preproc/` or `src/parsing/`, run the offline snapshot-107+ PHP-reference differential check as a discovery signal when the needed local tooling/corpus is available.
- Never commit PHP output as a test expectation without a live or corpus-backed Wikidot pin.
- Comment/include/iftags fixes require repeated-construct and post-expansion regression cases.
- The PR note must record the FTML commit and PHP-reference snapshot tag used for the differential check.
- Always wrap `examples/render_html_jsonl.rs` (`cargo build --example render_html_jsonl`, binary at `target/debug/examples/render_html_jsonl`) and parity/differential scripts (`scripts/wikidot_parity.py`, `scripts/audit_corpus_live.py`) in a hard per-invocation timeout (e.g., `timeout 5` / `timeout=5`) so a parser loop cannot wedge an agent.
- Check post-Tidy (`libtidy_wikidot.so`) output alongside raw `php_post_expand.php` before deleting empty-element normalizers or trusting PHP-only diffs.
- Include `## Validation` (with at least one `- ` bullet) in every PR body, and `## Behavior Impact` (citing `` `fixture-regression` ``, `` `non-impact` ``, or `` `parity-evidence` `` when no files under `test/`, `tests/`, or `verification/` change) for PRs touching `src/parsing/`, `src/render/`, `src/tree/`, `src/includes/`, or `src/preproc/`, to satisfy `scripts/check_pr_evidence.py`.

## Agent skills

### Issue tracker

Issues live in GitHub Issues and use the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Triage labels

Use the default five triage labels. See `docs/agents/triage-labels.md`.

### Domain docs

This is a single-context repo. See `docs/agents/domain.md`.

Agents run builds and tests autonomously in their own worktrees; no approval is required.
