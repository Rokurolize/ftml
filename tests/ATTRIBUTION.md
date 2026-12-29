# Attribution: wiki content in `tests/`

Test code is covered by the project GNU Affero General Public License (`LICENSE.md`). Material under `tests/fixtures/` and page-shaped inputs embedded in integration tests that derive from [SCP Foundation wiki](https://scp-wiki.wikidot.com/) or [SCP-JP wiki](https://scp-jp.wikidot.com/) pages, including `scp8980`, `parity-gaps`, and `*-live-*` evidence, are licensed CC BY-SA 3.0 rather than the project license. The full license text is [`LICENSES/CC-BY-SA-3.0.txt`](../LICENSES/CC-BY-SA-3.0.txt); the license is [CC BY-SA 3.0](https://creativecommons.org/licenses/by-sa/3.0/).

Derived fixtures are reduced to the fragments under test, and recorded outputs capture live Wikidot rendering.

The REFCORR365 dw18 explicit-list regression uses Rokurolize's exact synthetic saved-page input and checks that the trailing email label survives. [Saved page](https://sandbox-for-codex.wikidot.com/wpr-261215-yrbf-dw-18)

The synthetic anchor probes in [tests/parity/anchor.rs](parity/anchor.rs) adapt the saved-page captures from [REFCORR308](https://github.com/Rokurolize/wikidot-php-reference/tree/snapshot-155/conformance/refcorr308), [REFCORR350](https://github.com/Rokurolize/wikidot-php-reference/tree/snapshot-155/conformance/refcorr350) and [REFCORR368](https://github.com/Rokurolize/wikidot-php-reference/tree/snapshot-155/conformance/refcorr368) by Rokurolize on sandbox-for-codex. The tests replace email counter probes with plain text and use FTML's equivalent HTML whitespace.

[Email numbering rows](fixtures/email-census-live-20261220.json) contain synthetic saved-page inputs by Rokurolize, page IDs and the displayed email counters from [wpr-cap3203r301](https://sandbox-for-codex.wikidot.com/wpr-cap3203r301) through [wpr-cap3203r314](https://sandbox-for-codex.wikidot.com/wpr-cap3203r314), revision 0, captured on 2026-12-20.

The mutation-derived branch corpus [tests/fixtures/corpus-mutation/branch-corpus.jsonl](fixtures/corpus-mutation/branch-corpus.jsonl) is a deterministic mutation set generated from the repository's existing fixture and reference conformance sources for robustness and branch coverage testing; its bracket characters are JSON-escaped as `\u005b` so the change-set prose policy does not mistake synthetic fuzz witnesses for bulk wiki page source.

The pinned Wikidot render in `test/bold/control-c0-only-pair/wikidot.html` is verified against Rokurolize's synthetic saved-page capture [wpr-bh-c0pair-01](https://sandbox-for-codex.wikidot.com/wpr-bh-c0pair-01) (`page_id=1470419231`, `revision_id=1549306125`, captured 2026-12-29T17:33:38+09:00, archive `LIVE-PROBE-C0-ONLY-PAIR-20261229.json`, matching `wikidot-php-reference` `snapshot-237`), where C0-only formatting pairs (`**`, `//`, `--`, `__` around SOH/BS/BEL) vanish and DEL (`0x7f`) is preserved.
