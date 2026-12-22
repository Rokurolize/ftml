---
name: ftml-workflow
description: Use when creating or cleaning an FTML worktree slot, selecting Cargo profiles, sharing compiled dependencies through sccache, or checking which FTML CI workflows run on pull requests, schedules, and manual dispatch.
---

# FTML worktrees and CI workflows

## Isolated worktree slots

- Create isolated slots with `scripts/worktree_slot.sh create <slot> <branch>` and remove finished slots with `scripts/worktree_slot.sh clean <slot>`.
- Run `eval "$(scripts/worktree_slot.sh env <slot>)"` to keep the canonical in-worktree `target/` while sharing compiled dependencies via `RUSTC_WRAPPER=sccache` against host `sccache.service`; never copy `target/` across worktrees.

## Cargo profiles

- `[profile.dev]` sets `debug = false` and `opt-level = 2` on dependencies.
- `--profile probe` builds fast-linking optimized binaries without LTO for corpus/differential runs; `--profile debugging` enables full symbols.

## CI workflows

- Per-PR `.github/workflows/fmt.yml` runs `pr-policy` (`scripts/check_agent_text.py`, `scripts/check_pr_evidence.py`, `scripts/check_cargo_target_policy.py`, `scripts/check_parity_metadata.py`, path-selected verification via `scripts/select_verification_checks.py` / `scripts/run_selected_verification.py`, and the policy/metadata unit tests including `scripts/check_workflow_concurrency_test.py` and Codecov ingestion checks), `verification-formal` for selected verification checks, and `fmt` (`cargo fmt --check`).
- Scheduled or manual workflows run `test.yml`, `wikidot-robustness.yml`, `wikidot-live-rotation.yml`, and `wikidot-mutation.yml`; `feature-matrix.yml` also runs on pull requests and weekly, `coverage-classifier.yml` runs on pull requests, pushes, and weekly, `scheduled-coverage.yml` runs weekly, `codecov.yml` runs on pull requests, pushes, and manual dispatch, and `branch-coverage-experiment.yml` and `render-binary.yml` are manual.
