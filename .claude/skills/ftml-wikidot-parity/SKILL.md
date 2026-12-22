---
name: ftml-wikidot-parity
description: Use when running differential or parity checks, making a Wikidot parity claim, checking post-Tidy versus raw PHP reference output, or blessing an AST fixture against frozen PHP.
---

# FTML Wikidot parity and fixture pinning

## Differential and parity checks

- Run `python3 scripts/refcorr_diff.py --suite refcorrNNN --profile dev` for single-suite iteration.
- Run `python3 scripts/refcorr_diff.py --all-modern --oracle live-php --profile probe --only-diffs` for a fast full modern sweep against `wikidot-php-reference`. `--oracle expected` diffs saved outputs; `--oracle live-php` executes PHP live.
- Never commit PHP output without a live or corpus-backed Wikidot pin.
- In `wikidot-php-reference`, Stage 2 Tidy is `libtidy.so.58` via `Text_Wiki_Internal_Stage2Purifier::purifyStage2()`; `harness/batch.php render` runs Stage 1 plus Stage 2, and `render-raw` gives Stage 1 raw XHTML before Stage 2 Tidy. Check post-Tidy output alongside raw Stage 1 output before trusting PHP-only diffs or deleting empty-element normalizers.
- Add repeated-construct and post-expansion regressions for comment/include/iftags fixes.
- Wrap `examples/render_html_jsonl.rs` binaries, `scripts/wikidot_parity.py`, and `scripts/audit_corpus_live.py` in `timeout 5`.
- A parity claim's provenance is the saved-page URL, the page ID, the revision ID, and the timestamp of the capture it rests on; how to obtain each field is defined once in `wikidot-php-reference`'s `skills/live-capture/SKILL.md`.

## Blessing an AST fixture

- Use `python3 scripts/bless_ast_fixture.py <fixture_dir>` (e.g. `test/code/basic`) to regenerate a single AST fixture and cross-check `wikidot.html` against frozen PHP instead of broad `FTML_UPDATE_TESTS=1` sweeps.
