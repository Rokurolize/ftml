# FTML

## Where work goes

Development happens on this fork, `Rokurolize/ftml`. Open pull requests against this repository and name it explicitly (`gh pr create --repo Rokurolize/ftml`). The upstream `scpwiki/ftml` serves as a reference; pull requests and pushes go to the fork.

## Product and documentation

- `README.md`, `docs/WikijumpBoundary.md`, the workspace manifests, and nearby parser/render fixtures.
- FTML provides deterministic parsing and rendering primitives. Behavior requiring a site, page database, actor, URL arguments, query, import state, file service, permissions, or browser runtime belongs in Wikijump or another caller.
- For Wikidot compatibility, live Wikidot evidence and provenance-backed corpus examples outrank assumptions and local Wikijump output.
- Wikidot's inline nesting is Text_Wiki pairing followed by libtidy's inline stack. `docs/WikidotInlineNesting.md` states the rule. Reason from it before inferring a quirk from captures, and pin only live bytes.
- Corpus expectations are staged: `tree.json` records the parse tree only; rendering is judged from `wikidot.html` and `output.html`. Some constructs exist in only one layout (Wikijump-native blocks render literally in the Wikidot layout); judge each construct in the layout where it exists.
- Evidence from Wikidot's PagePreview route can differ from saved pages, notably for `[[iftags]]` gate evaluation; treat PagePreview-only verdicts as provisional until a saved page confirms them.

## Content licensing

- The fixture corpus in `test/`, page-derived data in `tests/`, and live-measured evidence in `verification/` are derived from SCP Foundation wiki and SCP-JP wiki pages and are licensed CC BY-SA 3.0, not under the project AGPL. Attribution lives in [`LICENSES/ATTRIBUTION-test-corpus.md`](LICENSES/ATTRIBUTION-test-corpus.md), [`tests/ATTRIBUTION.md`](tests/ATTRIBUTION.md), and [`verification/ATTRIBUTION.md`](verification/ATTRIBUTION.md); keep it intact when editing those areas, and share-alike applies to the material.
- Do not commit bulk verbatim wiki content (such as full page sources) to this repository; it is managed outside version control.
- New wiki-derived material is added only together with the attribution update that covers it.

## Development

- Never run an unbounded search rooted at the home directory (`find /home/roku`, `find ~`, or a recursive `rg` / `grep` started from `~`). The home directory holds very large trees - the SCP Wiki translation corpus at `~/src/Rokurolize/scp-wiki-translation`, other checkouts and worktrees, and build output - so a casual home-wide search can run for minutes, time out, and load the machine. Start every search from the specific repository or directory the task concerns, state the starting point and exclusions first, list files inside a repository with `git ls-files`, and search contents with `rg`. When `find` is unavoidable, prune heavy trees explicitly: at minimum the translation corpus (unless it is the task target), and any `target/`, `node_modules/`, and `.git/` directory.
- Search existing tests and helpers before adding parser or renderer behavior. Add focused positive and negative regression fixtures for changed syntax.
- A behavior confirmed against live Wikidot is pinned once, as a corpus fixture whose directory and input carry the intent; do not duplicate the same shape as a per-shape Rust test. Adjudicate a suspected divergence against existing pins and frozen parity captures before probing live.
- `FTML_UPDATE_TESTS=1` rewrites unrelated fixtures (a known `rel="noopener"` drift); revert every rewrite outside the fixtures the change owns before committing.
- Prefer simple local invariants over one-off abstraction. Split large modules when their responsibilities no longer fit clearly in one place.
- Remove task-owned branches, worktrees, target directories, and build artifacts when they are no longer useful.
- Cargo targets: normal development uses the canonical `target/` and compact profiles in `Cargo.toml`; candidate and one-shot CI builds use revision/role-specific `CARGO_TARGET_DIR` with `CARGO_INCREMENTAL=0`. Read `docs/development/cargo-target-policy.md` before changing build or cleanup behavior.

## Comments in code

- Do not add explanatory comments to code you write. Narration of what the code does, restatements of the code, step or phase narration, and section banners are not kept, in code, tests, fixtures, and scripts. Write the code, the assertion, or the log string so it says the thing itself. Commented-out code is deleted, never preserved inside a comment; git remembers it.
- Before recording a constraint in a comment, encode the constraint in a form the toolchain enforces: a type, a runtime check, a test, or a lint. Prose is the last resort, not the record.
- A comment is kept only when it states a reason the code itself cannot show, in one of these forms: a constraint imposed from outside the code (an external dependency, platform, vendor, or protocol whose behavior the code must match), stated as the bare constraint with no justification essay; an issue or RFC link explaining such a constraint; or measured behavior that looks wrong but is deliberate, when that behavior is imposed from outside. Surprise at this codebase's own behavior is encoded as a test or a type, never explained in a comment.
- Doc comments that define a public API contract, and legal or license headers, are kept. A lint suppression carries a comment only when the suppressed rule itself is faulty; a suppression for any other reason is fixed in the code instead.
- When your diff touches code carrying comments that fail this standard from earlier work, remove them in the same change.

## Decisions and documentation

- Do not add architecture decision records or documentation files to this repository. Code is the memory: a decision lives in the code, its types, and its tests, and its reasoning lives in the pull request or issue that carried the change. Working notes, investigations, and reports belong outside the repository.

## Writing prose

- Do not hard-wrap prose. In pull-request and issue bodies, comments, commit-message bodies, and Markdown documents, write each paragraph as a single line and let the renderer wrap it; a line break in the middle of a sentence fragments the text for machine translation and for anyone copying it. Lists, code blocks, and tables keep their own line structure.

## Code Review Rules

- Treat observable Wikidot behavior as the compatibility specification for `Layout::Wikidot` even when that behavior is insecure, unsafe, obsolete, or contrary to modern web best practices. A review objection based only on modern hardening is not a compatibility justification.
- For security-sensitive behavior, first establish what Wikidot actually does from live evidence or provenance-backed observations. When Wikidot demonstrably permits the behavior, the default compatibility disposition is to reproduce it and document the concern rather than silently harden the renderer or parser.
- Put discretionary security controls at the caller's deployment, network, privilege, or isolation boundary when possible instead of changing Wikidot-visible parsing or rendering semantics. Review FTML's Wikidot layout as a local compatibility component, not as a public Internet security boundary by default.
- Accept a deliberate divergence from evidenced Wikidot behavior only when reproducing it would violate an explicit deployment boundary or create a materially greater capability than Wikidot itself exposes. Record the evidence, the reason for divergence, and the containment boundary instead of appealing generically to "security" or "best practice".
- Treat HTTP resources, URL schemes, link attributes such as `noopener`, escaping, sanitization, and similarly security-relevant output as parity questions first: if Wikidot preserves or omits something observably, match that behavior unless the preceding divergence rule applies.
- Distinguish faithful reproduction of a Wikidot weakness from a vulnerability introduced by FTML. New capability or exposure that Wikidot does not exhibit remains an ordinary defect and should be reviewed as such.
- Compatibility covers malformed-input behavior and failure shapes too: a divergence is not excused because live's output looks broken, and it is never parked as "pathological on both sides". When live's underlying rule is not yet known, determine it from evidence and then reproduce it.

## Validation and delivery

- Choose validation in proportion to the changed surface. Typical commands are `cargo fmt --check`, focused `cargo test`, the full suite for general parser or renderer changes, and `RUSTFLAGS='-D warnings' cargo clippy --tests --no-deps`.

## Agent skills

### Issue tracker

Issues live in GitHub Issues and use the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Triage labels

Use the default five triage labels. See `docs/agents/triage-labels.md`.

### Domain docs

This is a single-context repo. See `docs/agents/domain.md`.

Agents run builds and tests autonomously in their own worktrees; no approval is required.
