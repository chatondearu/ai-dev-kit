#!/usr/bin/env bash
# shellcheck shell=bash
# Source-only library (no main). Host-wide slots for heavy verifies (#637).
# Role gate (or merge), or a command line that is `heavy` / starts with `heavy `
# or `heavy:`, takes one slot under $CDAMUX_HOME/heavy. Light commands do not.
# A dead pid frees the slot. The directory name is slot-<n>.<pid>, so reaping
# one holder cannot delete a successor that already published a different pid.
# One hold per process: a second acquire by the same pid reports the slot it
# already owns, and release drops it once.

# Default 1. Zero, a leading zero, or a non-numeric value falls back to 1
# (a 0-slot lock would wait forever).
orch_heavy_slots() {
  local n="${ORCH_HEAVY_SLOTS:-1}"
  case "$n" in
    ''|*[!0-9]*|0*) n=1 ;;
  esac
  printf '%s\n' "$n"
}

# Shared across repos. CDAMUX_HOME when set, else the cdamux state default.
orch_heavy_dir() {
  local home="${CDAMUX_HOME:-}"
  if [ -z "$home" ]; then
    home="${XDG_STATE_HOME:-$HOME/.local/state}/cdamux"
  fi
  printf '%s/heavy\n' "$home"
}

# 0 when this verify must take a slot.
orch_step_is_heavy() {
  local role="$1" cmd="$2" line trimmed
  case "$role" in
    gate|merge) return 0 ;;
  esac
  while IFS= read -r line || [ -n "$line" ]; do
    trimmed="${line#"${line%%[![:space:]]*}"}"
    case "$trimmed" in
      heavy|heavy[[:space:]]*|heavy:*) return 0 ;;
    esac
  done <<<"$cmd"
  return 1
}

# Drop the marker so eval does not try to run a command named heavy.
orch_heavy_strip() {
  local line trimmed first=1
  while IFS= read -r line || [ -n "$line" ]; do
    trimmed="${line#"${line%%[![:space:]]*}"}"
    case "$trimmed" in
      heavy) continue ;;
      heavy:*)
        trimmed="${trimmed#heavy:}"
        trimmed="${trimmed#"${trimmed%%[![:space:]]*}"}"
        ;;
      heavy[[:space:]]*)
        trimmed="${trimmed#heavy}"
        trimmed="${trimmed#"${trimmed%%[![:space:]]*}"}"
        ;;
      *) trimmed="$line" ;;
    esac
    [ -n "$trimmed" ] || continue
    if [ "$first" = 1 ]; then
      printf '%s' "$trimmed"
      first=0
    else
      printf '\n%s' "$trimmed"
    fi
  done <<<"$1"
}

# 0 when pid is running. A zombie is dead so a crashed holder cannot keep the slot.
_orch_heavy_pid_live() {
  local pid="$1" st
  kill -0 "$pid" 2>/dev/null || return 1
  st="$(ps -o stat= -p "$pid" 2>/dev/null | awk 'NR==1 { print $1 }')"
  case "$st" in
    Z*) return 1 ;;
  esac
  return 0
}

# Print the slot index and return 0 when $3 owns it. Return 1 when another live
# pid holds it. A dead pid is removed only by its own directory name.
_orch_heavy_try_slot() {
  local dir="$1" i="$2" pid="$3" mine other base opid busy=0
  mine="$dir/slot-$i.$pid"
  if [ -d "$mine" ]; then
    printf '%s\n' "$i"
    return 0
  fi
  for other in "$dir"/slot-"$i".*; do
    [ -d "$other" ] || continue
    base="${other##*/}"
    opid="${base#slot-$i.}"
    case "$opid" in
      ''|*[!0-9]*) rm -rf "$other"; continue ;;
    esac
    if _orch_heavy_pid_live "$opid"; then
      busy=1
      continue
    fi
    rm -rf "$other"
  done
  if [ "$busy" = 1 ]; then
    return 1
  fi
  if ! mkdir "$mine" 2>/dev/null; then
    return 1
  fi
  # Two waiters can both pass the scan. The one that sees a live peer drops.
  for other in "$dir"/slot-"$i".*; do
    [ -d "$other" ] || continue
    [ "$other" = "$mine" ] && continue
    base="${other##*/}"
    opid="${base#slot-$i.}"
    case "$opid" in
      ''|*[!0-9]*) rm -rf "$other"; continue ;;
    esac
    if _orch_heavy_pid_live "$opid"; then
      rm -rf "$mine"
      return 1
    fi
    rm -rf "$other"
  done
  printf '%s\n' "$pid" >"$mine/pid" || { rm -rf "$mine"; return 1; }
  printf '%s\n' "$i"
  return 0
}

# Publish phase=verify-wait once, so heartbeats and the silence clock can see the queue.
_orch_heavy_mark_wait() {
  local id dir
  [ -n "${_ORCH_HEAVY_WAIT_MARKED:-}" ] && return 0
  _ORCH_HEAVY_WAIT_MARKED=1
  id="${ORCH_WORKER_ID:-}"
  id="${id//[^A-Za-z0-9_-]/}"
  [ -n "$id" ] || return 0
  dir="${ORCH_REPO:-.}/.orch/run"
  mkdir -p "$dir"
  _ORCH_HEAVY_PREV_STATUS="$(cat "$dir/${id}.status" 2>/dev/null || true)"
  if declare -F orch_progress_set >/dev/null 2>&1; then
    orch_progress_set "$id" verify-wait "waiting for heavy lock"
  else
    printf 'verify-wait|waiting for heavy lock\n' >"$dir/${id}.status"
  fi
}

# Restore the phase from before the wait, if we are still the one showing it.
_orch_heavy_unmark_wait() {
  local id dir line phase msg
  [ -n "${_ORCH_HEAVY_WAIT_MARKED:-}" ] || return 0
  _ORCH_HEAVY_WAIT_MARKED=""
  id="${ORCH_WORKER_ID:-}"
  id="${id//[^A-Za-z0-9_-]/}"
  [ -n "$id" ] || return 0
  dir="${ORCH_REPO:-.}/.orch/run"
  line="$(cat "$dir/${id}.status" 2>/dev/null || true)"
  case "${line%%|*}" in
    verify-wait) ;;
    *) return 0 ;;
  esac
  if [ -z "${_ORCH_HEAVY_PREV_STATUS:-}" ]; then
    rm -f "$dir/${id}.status"
    return 0
  fi
  phase="${_ORCH_HEAVY_PREV_STATUS%%|*}"
  msg="${_ORCH_HEAVY_PREV_STATUS#*|}"
  if declare -F orch_progress_set >/dev/null 2>&1; then
    orch_progress_set "$id" "$phase" "$msg"
  else
    printf '%s\n' "$_ORCH_HEAVY_PREV_STATUS" >"$dir/${id}.status"
  fi
}

# Block until this process owns a slot. Sets progress phase verify-wait while it waits.
orch_heavy_acquire() {
  local slots dir pid i got=""
  slots="$(orch_heavy_slots)"
  dir="$(orch_heavy_dir)"
  pid="${BASHPID:-$$}"
  mkdir -p "$dir" || return 1
  while true; do
    i=1
    got=""
    while [ "$i" -le "$slots" ]; do
      if got="$(_orch_heavy_try_slot "$dir" "$i" "$pid")"; then
        break
      fi
      got=""
      i=$((i + 1))
    done
    if [ -n "$got" ]; then
      _ORCH_HEAVY_HELD="$got"
      _orch_heavy_unmark_wait
      return 0
    fi
    _orch_heavy_mark_wait
    # pid-derived jitter (0.05-0.09 s) so two waiters do not retry in lockstep
    sleep "0.0$((5 + $$ % 5))" || { _orch_heavy_unmark_wait; return 1; }
  done
}

# Drop the slot this process holds. A crash skips this; the next acquire reaps the pid.
orch_heavy_release() {
  local dir pid slot
  _orch_heavy_unmark_wait
  [ -n "${_ORCH_HEAVY_HELD:-}" ] || return 0
  dir="$(orch_heavy_dir)"
  pid="${BASHPID:-$$}"
  slot="$_ORCH_HEAVY_HELD"
  _ORCH_HEAVY_HELD=""
  rm -rf "$dir/slot-$slot.$pid"
}

# Run $3 in $1. $2 is 1 when the caller already decided the step is heavy.
# The slot is released when the command fails.
orch_heavy_exec() {
  local dir="$1" heavy="$2" cmd="$3" rc=0
  if [ "$heavy" = 1 ]; then
    orch_heavy_acquire || return 1
  fi
  # A new bash: `set -e` is ignored in any subshell of an `||`, `if` or `!` caller.
  (cd "$dir" && exec "$BASH" -euo pipefail -c "$cmd") || rc=$?
  if [ "$heavy" = 1 ]; then
    orch_heavy_release
  fi
  return "$rc"
}

# 0 while this worker is queued on the heavy lock. The silence clock freezes then.
orch_heavy_clock_paused() {
  local id line
  id="${ORCH_WORKER_ID:-}"
  id="${id//[^A-Za-z0-9_-]/}"
  [ -n "$id" ] || return 1
  line="$(cat "${ORCH_REPO:-.}/.orch/run/${id}.status" 2>/dev/null || true)"
  case "${line%%|*}" in
    verify-wait) return 0 ;;
  esac
  return 1
}
