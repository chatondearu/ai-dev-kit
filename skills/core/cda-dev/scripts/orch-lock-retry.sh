#!/usr/bin/env bash
# Background launcher (ADR-020 decision 4): run orch.sh; on exit 75 report the
# holding run, wait until .orch/orch.lock can be taken, then run the same argv
# once. A second 75 reports and stops. The wait does not hold the flock, and
# this script never spawns workers. orch-auto and merge.lock are not this path.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=lib/worktree.sh
source "$ROOT/lib/worktree.sh"
# shellcheck source=lib/cdamux_state.sh
source "$ROOT/lib/cdamux_state.sh"

# Test seam: a fake orch binary. Production is the sibling orch.sh.
ORCH_BIN="${ORCH_LOCK_RETRY_BIN:-$ROOT/orch.sh}"

# Last --repo wins, same as orch.sh. Missing flag → the current directory.
repo_from_args() {
  local prev="" a repo=""
  for a in "$@"; do
    if [ "$prev" = "--repo" ]; then
      repo="$a"
    fi
    prev="$a"
  done
  if [ -n "$repo" ]; then
    printf '%s\n' "$repo"
  else
    pwd
  fi
}

# Parent kind=report with the line orch.sh already printed. No parent → no-op.
report_held() {
  local text="$1" parent="${CDAMUX_AGENT_ID:-}"
  [ -n "$parent" ] && [ -n "$text" ] || return 0
  orch_cdamux_msg_send "$parent" report "$text" "$parent"
}

# 0 when a new process could take the repo lock. The probe drops it at once:
# a blocking flock would own the lock the moment the holder releases it, and
# the retry's flock -n would exit 75 again.
lock_is_free() {
  local lock="$1" dir owner
  if command -v flock >/dev/null 2>&1; then
    flock -n "$lock" -c true
    return
  fi
  dir="${lock}.d"
  [ -d "$dir" ] || return 0
  owner="$(cat "$dir/pid" 2>/dev/null || true)"
  # Empty pid: the owner is between mkdir and its pid write — still held.
  # A dead pid is released; lock.sh takes the stale dir over. We do not.
  if [ -z "$owner" ] || kill -0 "$owner" 2>/dev/null; then
    return 1
  fi
  return 0
}

wait_released() {
  local lock="$1"
  mkdir -p "$(dirname "$lock")"
  while ! lock_is_free "$lock"; do
    sleep 0.2
  done
}

LAST_RC=0
LAST_LINE=""
_fifo=""
cleanup() {
  if [ -n "${_fifo:-}" ]; then
    rm -f "$_fifo"
  fi
}
trap cleanup EXIT

run_once() {
  local err tee_pid
  err="$(mktemp)"
  _fifo="$(mktemp -u)"
  mkfifo "$_fifo"
  tee "$err" <"$_fifo" >&2 &
  tee_pid=$!
  set +e
  "$ORCH_BIN" "$@" 2>"$_fifo"
  LAST_RC=$?
  set -e
  wait "$tee_pid" || true
  rm -f "$_fifo"
  _fifo=""
  LAST_LINE="$(grep -m1 'lock held by run ' "$err" || true)"
  rm -f "$err"
}

lock="$(orch_repo_root "$(repo_from_args "$@")")/.orch/orch.lock"

run_once "$@"
if [ "$LAST_RC" -ne 75 ]; then
  exit "$LAST_RC"
fi
report_held "$LAST_LINE"
wait_released "$lock"
run_once "$@"
if [ "$LAST_RC" -eq 75 ]; then
  report_held "$LAST_LINE"
fi
exit "$LAST_RC"
