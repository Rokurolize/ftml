#!/usr/bin/env bash
set -euo pipefail

WORKTREE_ROOT="${FTML_WORKTREE_ROOT:-${HOME:-}/worktrees}"
case "$WORKTREE_ROOT" in
  /*) ;;
  *) WORKTREE_ROOT="${PWD}/${WORKTREE_ROOT}" ;;
esac
WORKTREE_ROOT="${WORKTREE_ROOT%/}"
if [[ -z "$WORKTREE_ROOT" ]]; then
  echo "[worktree_slot] FTML_WORKTREE_ROOT must not be empty or \"/\"" >&2
  exit 2
fi

usage() {
  cat <<'USAGE'
Usage: scripts/worktree_slot.sh <command> [options]

Commands:
  create <slot> <branch>  Create an isolated git worktree at
                          $FTML_WORKTREE_ROOT/<slot> (default: ~/worktrees/<slot>)
                          on <branch>, creating the branch from origin/main
                          (falling back to main, then HEAD) if needed.
                          <slot> may instead be an absolute path.
  clean <slot> [--force]  Remove the registered worktree for <slot> with
                          `git worktree remove` and prune stale registrations.
                          The branch is kept. Refuses the main worktree and
                          any path that is not a registered worktree.
  env <slot>              Print shell exports for the slot: export
                          FTML_WORKTREE_ROOT, unset CARGO_TARGET_DIR so the
                          canonical in-worktree target/ from .cargo/config.toml
                          is used, and set RUSTC_WRAPPER=sccache when
                          sccache is available.
                          Use with eval, for example:
                          eval "$(scripts/worktree_slot.sh env <slot>)"

Environment:
  FTML_WORKTREE_ROOT      Parent directory for slot worktrees.
USAGE
}

die() {
  echo "[worktree_slot] $*" >&2
  exit 1
}

canon() {
  if command -v realpath >/dev/null 2>&1; then
    realpath -m "$1"
  else
    printf '%s\n' "$1"
  fi
}

validate_slot_name() {
  local name="$1"
  if [[ ! "$name" =~ ^[A-Za-z0-9][A-Za-z0-9._-]*$ ]] || [[ "$name" == *".."* ]]; then
    die "invalid slot name: $name"
  fi
}

validate_branch() {
  local branch="$1"
  case "$branch" in
    -*|*..*|*//*|*/|*.|*" "*|*"~"*|*"^"*|*":"*|*"?"*|*"*"*|*"["*|*\\*|*"@{")
      die "invalid branch name: $branch"
      ;;
  esac
  if [[ ! "$branch" =~ ^[A-Za-z0-9][A-Za-z0-9._/-]*$ ]]; then
    die "invalid branch name: $branch"
  fi
}

slot_path() {
  local slot="$1"
  case "$slot" in
    *".."*|*" "*)
      die "invalid slot: $slot"
      ;;
  esac
  if [[ "$slot" == /* ]]; then
    local trimmed="${slot%/}"
    validate_slot_name "$(basename -- "$trimmed")"
    canon "$trimmed"
  else
    if [[ -z "${HOME:-}" && -z "${FTML_WORKTREE_ROOT:-}" ]]; then
      die "HOME or FTML_WORKTREE_ROOT is required for a relative slot"
    fi
    validate_slot_name "$slot"
    canon "${WORKTREE_ROOT}/${slot}"
  fi
}

require_git_repo() {
  if ! git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    die "not inside a git worktree"
  fi
}

is_registered() {
  local path="$1"
  git worktree list --porcelain | grep -Fxq "worktree ${path}"
}

main_worktree() {
  git worktree list --porcelain | sed -n '1s/^worktree //p'
}

sccache_bin() {
  if command -v sccache >/dev/null 2>&1; then
    command -v sccache
  elif [[ -x "${HOME:-}/.cargo/bin/sccache" ]]; then
    printf '%s\n' "${HOME}/.cargo/bin/sccache"
  else
    return 1
  fi
}

print_next() {
  local path="$1" branch="$2" slot="$3"
  printf 'Created worktree %s on branch %s\n' "$path" "$branch"
  printf 'Build target: %s/target (.cargo/config.toml target-dir = "target" inside the worktree; no external CARGO_TARGET_DIR)\n' "$path"
  local local_bin=""
  if local_bin="$(sccache_bin)"; then
    printf 'sccache: %s\n' "$local_bin"
  else
    printf 'sccache: not found (RUSTC_WRAPPER left unset by env)\n'
  fi
  if [[ -n "${CARGO_TARGET_DIR:-}" ]]; then
    printf 'Note: CARGO_TARGET_DIR is currently set to %s; the slot env unsets it so builds use the in-worktree target.\n' "$CARGO_TARGET_DIR"
  fi
  printf 'Next:\n'
  printf '  cd %q\n' "$path"
  local script="$0"
  case "$script" in
    /*) ;;
    *) script="${PWD}/${script}" ;;
  esac
  script="$(canon "$script")"
  printf '  eval "$(FTML_WORKTREE_ROOT=%q %q env %q)"\n' "$WORKTREE_ROOT" "$script" "$slot"
}

cmd_create() {
  if [[ $# -ne 2 ]]; then
    usage >&2
    exit 2
  fi
  local slot="$1" branch="$2"
  validate_branch "$branch"
  local path
  path="$(slot_path "$slot")"
  require_git_repo
  mkdir -p "$(dirname -- "$path")"

  if [[ -e "$path" ]]; then
    if is_registered "$path"; then
      local current
      current="$(git -C "$path" branch --show-current 2>/dev/null || true)"
      if [[ "$current" == "$branch" ]]; then
        print_next "$path" "$branch" "$slot"
        exit 0
      fi
    fi
    die "path already exists and is not the requested worktree: $path"
  fi

  if git rev-parse --verify --quiet "refs/heads/${branch}" >/dev/null \
    || git rev-parse --verify --quiet "refs/remotes/origin/${branch}" >/dev/null; then
    git worktree add "$path" "$branch"
  else
    local base="HEAD"
    if git rev-parse --verify --quiet "refs/remotes/origin/main" >/dev/null; then
      base="origin/main"
    elif git rev-parse --verify --quiet "refs/heads/main" >/dev/null; then
      base="main"
    fi
    git worktree add -b "$branch" "$path" "$base"
  fi

  if [[ -f "${path}/.cargo/config.toml" ]] \
    && grep -Eq '^[[:space:]]*target-dir[[:space:]]*=[[:space:]]*"target"[[:space:]]*$' "${path}/.cargo/config.toml"; then
    :
  else
    echo "[worktree_slot] warning: ${path}/.cargo/config.toml does not set target-dir = \"target\"" >&2
  fi

  print_next "$path" "$branch" "$slot"
}

cmd_clean() {
  if [[ $# -lt 1 || $# -gt 2 ]]; then
    usage >&2
    exit 2
  fi
  local slot="$1" force=0
  if [[ $# -eq 2 ]]; then
    if [[ "$2" == "--force" ]]; then
      force=1
    else
      usage >&2
      exit 2
    fi
  fi
  local path
  path="$(slot_path "$slot")"
  require_git_repo

  if [[ ! -d "$path" ]]; then
    die "no such slot directory: $path"
  fi
  if [[ "$path" == "$(main_worktree)" ]]; then
    die "refusing to clean the main worktree: $path"
  fi
  if ! is_registered "$path"; then
    die "not a registered git worktree; refusing to remove: $path"
  fi
  case "${PWD}/" in
    "${path}/"*)
      die "cd out of ${path} before cleaning it"
      ;;
  esac

  local branch
  branch="$(git -C "$path" branch --show-current 2>/dev/null || true)"

  if [[ "$force" == "1" ]]; then
    git worktree remove --force "$path"
  else
    git worktree remove "$path"
  fi
  git worktree prune

  if [[ -e "$path" ]]; then
    die "worktree removal left ${path} behind"
  fi
  if [[ -n "$branch" ]]; then
    echo "[worktree_slot] removed ${path} (branch ${branch} kept)"
  else
    echo "[worktree_slot] removed ${path} (branch kept)"
  fi
}

cmd_env() {
  if [[ $# -ne 1 ]]; then
    usage >&2
    exit 2
  fi
  local path
  path="$(slot_path "$1")"
  if [[ ! -d "$path" ]]; then
    die "no such slot directory: $path"
  fi
  printf 'export FTML_WORKTREE_ROOT=%q\n' "$(canon "$WORKTREE_ROOT")"
  printf 'unset CARGO_TARGET_DIR\n'
  printf 'unset CARGO_BUILD_RUSTC_WRAPPER\n'
  local local_bin=""
  if local_bin="$(sccache_bin)"; then
    printf 'export RUSTC_WRAPPER=%q\n' "$local_bin"
    printf 'export SCCACHE_ALLOW_INCREMENTAL=1\n'
  fi
  printf 'export CARGO_INCREMENTAL=1\n'
}

if [[ $# -lt 1 ]]; then
  usage >&2
  exit 2
fi

case "$1" in
  create)
    shift
    cmd_create "$@"
    ;;
  clean)
    shift
    cmd_clean "$@"
    ;;
  env)
    shift
    cmd_env "$@"
    ;;
  -h|--help)
    usage
    ;;
  *)
    echo "[worktree_slot] unknown command: $1" >&2
    usage >&2
    exit 2
    ;;
esac
