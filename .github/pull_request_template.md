## Summary

<!-- Briefly describe what changed and why. Write each prose paragraph as one unwrapped line. -->

- <change and rationale>

## Behavior Impact

<!-- Required when touching `src/{parsing,render,tree,includes,preproc}/` without `test/`/`tests/`/`verification/` changes (enforced by `scripts/check_pr_evidence.py`). Cite `fixture-regression`, `non-impact`, or `parity-evidence`, and link live/corpus provenance or `tests/fixtures/wikidot-parity/` case IDs for `wikidot-parity` PRs. -->

- <`fixture-regression` | `non-impact` | `parity-evidence` and brief explanation>

## Validation

<!-- Required by `scripts/check_pr_evidence.py` (at least one `- ` bullet with exact commands and pass counts). -->

- `./scripts/fast_check.sh --quick`
- `cargo test --test parity` / `cargo nextest run --tests --no-fail-fast`
- `python3 scripts/refcorr_diff.py --all-modern --oracle live-php --profile probe --only-diffs`
- `python3 scripts/check_agent_text.py --base origin/main`

## Risks & Follow-ups

<!-- Note any deliberate divergence, attribution update (`LICENSES/ATTRIBUTION-test-corpus.*`), or downstream Wikijump pin bump needed. Remove if none. -->

- <risk, attribution update, or downstream pin note; remove if none>
