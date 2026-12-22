#!/usr/bin/env bash
set -euo pipefail

max_attempts="${GH_API_RETRY_MAX_ATTEMPTS:-4}"
delays_raw="${GH_API_RETRY_DELAYS:-2 5 10}"
gh_bin="${GH_API_RETRY_BIN:-gh}"

read -r -a delays <<< "$delays_raw"

if [[ ! "$max_attempts" =~ ^[1-9][0-9]*$ ]]; then
  echo "invalid GH_API_RETRY_MAX_ATTEMPTS: $max_attempts" >&2
  exit 2
fi

stdout_file="$(mktemp)"
stderr_file="$(mktemp)"
trap 'rm -f "$stdout_file" "$stderr_file"' EXIT

is_transient_failure() {
  local err_file="$1"
  if grep -Eq 'HTTP 4[0-9][0-9]\b|\(HTTP 4[0-9][0-9]\)' "$err_file"; then
    return 1
  fi
  grep -Eiq 'HTTP 5[0-9][0-9]\b|\(HTTP 5[0-9][0-9]\)|Bad Gateway|Service Unavailable|Gateway Timeout|Internal Server Error|error connecting to|connection reset by peer|connection refused|TLS handshake timeout|context deadline exceeded|i/o timeout|unexpected EOF|: EOF$|temporary failure|no such host|dial tcp' "$err_file"
}

attempt=1
while true; do
  : > "$stdout_file"
  : > "$stderr_file"
  status=0
  "$gh_bin" api "$@" >"$stdout_file" 2>"$stderr_file" || status=$?
  if [ "$status" -eq 0 ]; then
    cat "$stdout_file"
    cat "$stderr_file" >&2
    exit 0
  fi

  if [ "$attempt" -lt "$max_attempts" ] && is_transient_failure "$stderr_file"; then
    delay_index=$((attempt - 1))
    if [ "${#delays[@]}" -eq 0 ]; then
      delay=0
    elif [ "$delay_index" -lt "${#delays[@]}" ]; then
      delay="${delays[$delay_index]}"
    else
      delay="${delays[$((${#delays[@]} - 1))]}"
    fi
    echo "gh api transient failure on attempt ${attempt}/${max_attempts} (exit ${status}); retrying in ${delay}s" >&2
    cat "$stderr_file" >&2
    if [ "$delay" != "0" ]; then
      sleep "$delay"
    fi
    attempt=$((attempt + 1))
    continue
  fi

  cat "$stdout_file"
  cat "$stderr_file" >&2
  exit "$status"
done
