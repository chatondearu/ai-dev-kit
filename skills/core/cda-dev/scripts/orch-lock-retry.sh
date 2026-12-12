#!/usr/bin/env bash
# Background launcher (ADR-020 decision 4, amended 2026-12-11; PLAN-549): run
# orch.sh. On exit 75, write the job to .orch/queue/ for the run that holds the
# lock, start a detached drain waiter, print `queued for run <id>` and exit 0.
# When the job cannot be queued, fall back to #462: report the holding run, wait
# until .orch/orch.lock can be taken, run the same argv once; a second 75 reports
# and stops. This script never spawns workers. orch-auto and merge.lock are not
# this path.
#
#   orch-lock-retry.sh <orch.sh argv>
#   orch-lock-retry.sh --drain <job id> --repo DIR     (the waiter, started detached)
set -euo pipefail
ROOT="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=lib/worktree.sh
source "$ROOT/lib/worktree.sh"
# shellcheck source=lib/cdamux_state.sh
source "$ROOT/lib/cdamux_state.sh"
# shellcheck source=lib/queue.sh
source "$ROOT/lib/queue.sh"

# Test seam: a fake orch binary. Production is the sibling orch.sh.
ORCH_BIN="${ORCH_LOCK_RETRY_BIN:-$ROOT/orch.sh}"
export ORCH_QUEUE_WAITER="$ROOT/orch-lock-retry.sh"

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

# Run id named in a `lock held by run <id>` line (empty when none).
held_run_id() {
  local re='lock held by run ([^ ]+)'
  if [[ "$1" =~ $re ]]; then printf '%s\n' "${BASH_REMATCH[1]}"; fi
}

# Queue the job described by orch.sh argv. Prints the job id. Returns 1 when the argv
# is not queueable (run-level flags: --sandbox, --graph-plan, --dry-run, unknown) or
# the job cannot be written; the caller then takes the #462 path.
enqueue_job() {
  local mode="" pr="" env='{}' k issues=()
  command -v jq >/dev/null 2>&1 || return 1
  for k in $ORCH_QUEUE_ENV_KEYS; do
    [ -n "${!k+x}" ] || continue
    env="$(jq -c --arg k "$k" --arg v "${!k}" '.[$k] = $v' <<<"$env")" || return 1
  done
  while [ $# -gt 0 ]; do
    case "$1" in
      --mode) mode="${2:-}"; shift ;;
      --repo) shift ;;
      --issue) issues+=("${2:-}"); shift ;;
      --pr) pr="$(orch_pr_number "${2:-}")"; shift ;;
      --agent) env="$(jq -c --arg v "${2:-}" '.ORCH_AGENT = $v' <<<"$env")" || return 1; shift ;;
      --max-iter) env="$(jq -c --arg v "${2:-}" '.ORCH_MAX_ITER = $v' <<<"$env")" || return 1; shift ;;
      --force-clean) env="$(jq -c '.ORCH_FORCE_CLEAN = "1"' <<<"$env")" || return 1 ;;
      # Run-level: the holder's settings apply.
      --max-parallel) shift ;;
      --fail-fast|--no-progress|--no-graph) ;;
      *) return 1 ;;
    esac
    shift
  done
  orch_queue_enqueue "$mode" "$pr" "${CDAMUX_AGENT_ID:-}" "$env" "${issues[@]+"${issues[@]}"}"
}

# Run id recorded next to the lock (flock or mkdir mode).
lock_run_id() {
  cat "$1.run" 2>/dev/null || cat "$1.d/run" 2>/dev/null || echo unknown
}

# The waiter: loop while job $1 exists (queued or claimed). A live worker on the job or
# a live holder (holder.pid) will finish it: wait. Else a free lock → `orch.sh --mode
# drain`. Never exits on 75: a SIGKILLed run's pool children keep the flock until they
# exit, so "held" does not prove a run will drain. ORCH_QUEUE_WAIT_SECS counts only time
# with no live holder and no live worker; on expiry the requester gets one kind=error
# and the job stays queued for the next run.
drain_main() {
  local job="" repo="" lock f start now wait_secs poll req v
  while [ $# -gt 0 ]; do
    case "$1" in
      --drain) job="${2:-}"; shift ;;
      --repo) repo="${2:-}"; shift ;;
      *) echo "orch-lock-retry --drain: unknown $1" >&2; return 2 ;;
    esac
    shift
  done
  [[ "$job" =~ ^[0-9]{8}T[0-9]{6}Z-[0-9a-f]{8}$ ]] || { echo "orch-lock-retry --drain: bad job id" >&2; return 2; }
  for v in $ORCH_QUEUE_RUN_VARS; do unset "$v"; done
  ORCH_REPO="$(orch_repo_root "${repo:-$(pwd)}")"
  export ORCH_REPO
  lock="$ORCH_REPO/.orch/orch.lock"
  wait_secs="${ORCH_QUEUE_WAIT_SECS:-14400}"
  poll="${ORCH_QUEUE_WAIT_POLL:-2}"
  start="$(date +%s)"
  while f="$(orch_queue_find "$job")"; do
    # $f may have been claimed since the find above: re-resolve before judging liveness.
    if orch_queue_job_live "$f" || orch_queue_holder_alive \
      || { f="$(orch_queue_find "$job")" && orch_queue_job_live "$f"; }; then
      start="$(date +%s)"
      # Skip the expiry check: the clock may tick between two reads.
      sleep "$poll"
      continue
    elif ! f="$(orch_queue_find "$job")"; then
      break
    elif lock_is_free "$lock"; then
      run_once --mode drain --repo "$ORCH_REPO"
      orch_queue_find "$job" >/dev/null || break
    fi
    now="$(date +%s)"
    if [ $((now - start)) -ge "$wait_secs" ]; then
      req="$(jq -r '.requester // empty' "$f" 2>/dev/null || true)"
      printf 'orch-lock-retry: job %s still queued after %ss\n' "$job" "$wait_secs" >&2
      [ -z "$req" ] || orch_cdamux_msg_send "$req" error \
        "orch: job $job still queued after ${wait_secs}s: lock held by run $(lock_run_id "$lock") with no live holder (job kept in .orch/queue)" "$req"
      return 1
    fi
    sleep "$poll"
  done
  return 0
}

if [ "${1:-}" = --drain ]; then
  rc=0
  drain_main "$@" || rc=$?
  exit "$rc"
fi

repo="$(orch_repo_root "$(repo_from_args "$@")")"
lock="$repo/.orch/orch.lock"

run_once "$@"
if [ "$LAST_RC" -ne 75 ]; then
  exit "$LAST_RC"
fi
held="$(held_run_id "$LAST_LINE")"
export ORCH_REPO="$repo"
if job="$(enqueue_job "$@")"; then
  # The waiter re-checks the lock after enqueue: a run that released it between our
  # 75 and the enqueue never sees this job (the other side of the post-release check).
  orch_queue_start_waiter "$job"
  printf 'queued for run %s (job %s)\n' "${held:-unknown}" "$job"
  report_held "orch: queued job $job for run ${held:-unknown}"
  exit 0
fi
printf 'orch-lock-retry: job not queueable; waiting for the lock (#462)\n' >&2
report_held "$LAST_LINE"
wait_released "$lock"
run_once "$@"
if [ "$LAST_RC" -eq 75 ]; then
  report_held "$LAST_LINE"
fi
exit "$LAST_RC"
