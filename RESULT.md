# RESULT

- Delivered the #2096 Wikidot strikethrough fix on `lane/devin-ftml-live-2096`: VT/FF-padded literal `--` markers now render as em-dash typography rather than remaining hyphens.
- Live evidence: https://sandbox-for-codex.wikidot.com/ftml-batch-verify-20261207-210426-97fdd2a7 revision 0 / revision id `1548869499`, source sha256 `97fdd2a76cca8f3ae0bdbb08b5a1318b988d2e508737c32c8e72a3d5cd1abfd3`; 10/10 cases found and stable.
- The four AST failures were the pre-existing `vt-lead-body`, `vt-trail-body`, `ff-lead-body`, and `ff-trail-body` fixtures pinning literal hyphens without live support; live contradicted those pins and confirmed `&#8212;` output, so those four expectations were updated.
- Validation: `cargo fmt --check` pass; `cargo test --lib` pass, 1448 passed / 0 failed / 13 ignored; `RUSTFLAGS='-D warnings' cargo clippy --tests --no-deps` pass; six-case snapshot-108 differential probe had 0 timeouts/errors and matched after removing only the PHP final-newline artifact.
