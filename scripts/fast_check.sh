#!/usr/bin/env bash
# Fast local validation wrapper for FTML worktrees.
# Auto-enables sccache + mold/lld and overlaps fast policy checks with cargo test/clippy.
set -euo pipefail

export PATH="${HOME}/.cargo/bin:${PATH}"
export OFFLINE_LOCK=1
export WIKIDOT_LIVE_DISABLED=1

BASE_REF="origin/main"
RUN_CLIPPY=1
USE_NEXTEST=0
SHARED_TARGET="${FTML_SHARED_TARGET:-0}"
PR_TITLE=""
PR_BODY_FILE=""
TEST_FILTER=()

while [[ $# -gt 0 ]]; do
  case "$1" in
    --base) BASE_REF="$2"; shift 2 ;;
    --quick) RUN_CLIPPY=0; shift ;;
    --nextest) USE_NEXTEST=1; shift ;;
    --shared-target) SHARED_TARGET=1; shift ;;
    --pr-title) PR_TITLE="$2"; shift 2 ;;
    --pr-body-file) PR_BODY_FILE="$2"; shift 2 ;;
    --) shift; TEST_FILTER=("$@"); break ;;
    -h|--help)
      cat <<'USAGE'
Usage: scripts/fast_check.sh [options] [-- <test-filter...>]
  --base <ref>          Base ref for check_agent_text.py (default: origin/main)
  --quick               Skip clippy (run fmt + policy + unit tests only)
  --nextest             Use `cargo nextest run --lib` instead of `cargo test --lib`
  --shared-target       Use shared CARGO_TARGET_DIR (~/.cache/ftml-shared-target)
  --pr-title <title>    Also run check_pr_evidence.py with --title
  --pr-body-file <path> Also run check_pr_evidence.py with --body-file
USAGE
      exit 0
      ;;
    *) TEST_FILTER+=("$1"); shift ;;
  esac
done

if [[ -z "${RUSTC_WRAPPER:-}" ]] && command -v sccache >/dev/null 2>&1; then
  export RUSTC_WRAPPER="sccache"
  export CARGO_INCREMENTAL=0
fi

if [[ "${RUSTFLAGS:-}" != *"-fuse-ld="* ]]; then
  if command -v mold >/dev/null 2>&1; then
    export RUSTFLAGS="${RUSTFLAGS:+${RUSTFLAGS} }-C link-arg=-fuse-ld=mold"
  elif command -v ld.lld >/dev/null 2>&1 && command -v clang >/dev/null 2>&1; then
    export RUSTFLAGS="${RUSTFLAGS:+${RUSTFLAGS} }-C link-arg=-fuse-ld=lld"
  fi
fi

if [[ "${SHARED_TARGET}" == "1" ]] && [[ -z "${CARGO_TARGET_DIR:-}" ]]; then
  export CARGO_TARGET_DIR="${XDG_CACHE_HOME:-${HOME}/.cache}/ftml-shared-target"
fi

now_ms() { date +%s%3N; }
fmt_sec() { awk -v ms="$1" 'BEGIN { printf "%.2fs", ms / 1000.0 }'; }

T_ALL="$(now_ms)"
echo "[fast_check] wrapper=${RUSTC_WRAPPER:-none} rustflags='${RUSTFLAGS:-}' target_dir='${CARGO_TARGET_DIR:-target}'"

LOG_DIR="$(mktemp -d)"
trap 'rm -rf "$LOG_DIR"' EXIT

run_bg() {
  local name="$1"; shift
  (
    local t0; t0="$(now_ms)"
    if "$@" >"${LOG_DIR}/${name}.log" 2>&1; then
      echo "0 $(( $(now_ms) - t0 ))" >"${LOG_DIR}/${name}.status"
    else
      echo "1 $(( $(now_ms) - t0 ))" >"${LOG_DIR}/${name}.status"
    fi
  ) &
  BG_PIDS+=("$!")
  BG_NAMES+=("$name")
}

BG_PIDS=()
BG_NAMES=()
run_bg fmt cargo fmt --check
run_bg agent_text python3 scripts/check_agent_text.py --base "$BASE_REF"
run_bg cargo_policy python3 scripts/check_cargo_target_policy.py

if [[ -n "$PR_TITLE" ]] && [[ -n "$PR_BODY_FILE" ]]; then
  git diff --name-only "$BASE_REF" >"${LOG_DIR}/paths.txt"
  run_bg pr_evidence python3 scripts/check_pr_evidence.py \
    --title "$PR_TITLE" --body-file "$PR_BODY_FILE" --paths-file "${LOG_DIR}/paths.txt"
fi

T_TEST="$(now_ms)"
if [[ "$USE_NEXTEST" == "1" ]] && command -v cargo-nextest >/dev/null 2>&1; then
  TEST_RUNNER="cargo nextest run --lib"
  cargo nextest run --lib "${TEST_FILTER[@]}"
else
  TEST_RUNNER="cargo test --lib"
  cargo test --lib "${TEST_FILTER[@]}"
fi
TEST_MS=$(( $(now_ms) - T_TEST ))

CLIPPY_MS=0
if [[ "$RUN_CLIPPY" == "1" ]]; then
  T_CLIPPY="$(now_ms)"
  cargo clippy --all-targets -- -D warnings
  CLIPPY_MS=$(( $(now_ms) - T_CLIPPY ))
fi

FAILED=0
echo "=== fast_check timing summary ==="
for i in "${!BG_PIDS[@]}"; do
  wait "${BG_PIDS[$i]}" || true
  name="${BG_NAMES[$i]}"
  read -r rc ms <"${LOG_DIR}/${name}.status"
  if [[ "$rc" != "0" ]]; then
    FAILED=1
    echo "  [FAIL] ${name} ($(fmt_sec "$ms"))"
    cat "${LOG_DIR}/${name}.log"
  else
    echo "  [PASS] ${name} ($(fmt_sec "$ms"))"
  fi
done
echo "  [PASS] ${TEST_RUNNER} ($(fmt_sec "$TEST_MS"))"
if [[ "$RUN_CLIPPY" == "1" ]]; then
  echo "  [PASS] clippy ($(fmt_sec "$CLIPPY_MS"))"
fi
echo "  [TOTAL] wall=$(fmt_sec $(( $(now_ms) - T_ALL )))"

exit "$FAILED"
