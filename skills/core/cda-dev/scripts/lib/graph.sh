#!/usr/bin/env bash
# shellcheck shell=bash
# Live orchestration graph under $CDAMUX_HOME/runs/<run_id>.json via `cdamux state`
# (ADR-011 §5 hard cut #252). Without cdamux: silent no-op (ADR-001). Repo `.orch/`
# keeps work artefacts only — no status.json / .orch/graph writers.

_ORCH_CDAMUX_STATE_LIB="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/cdamux_state.sh"
# shellcheck source=cdamux_state.sh
source "$_ORCH_CDAMUX_STATE_LIB"
unset _ORCH_CDAMUX_STATE_LIB

# Path of the run file under CDAMUX_HOME when resolvable (readers/tests); else empty.
orch_graph_file() {
  orch_cdamux_run_path "${ORCH_RUN_ID:-}" 2>/dev/null || true
}

orch_graph_enabled() {
  case "${ORCH_GRAPH:-1}" in
    0|off|false|no) return 1;;
  esac
  return 0
}

# Graph state needs cdamux on PATH (hard cut — no in-repo fallback).
orch_graph_writable() {
  orch_graph_enabled && orch_cdamux_available && command -v jq >/dev/null 2>&1
}

orch_graph_now() {
  date -u +%Y-%m-%dT%H:%M:%SZ 2>/dev/null || date -u +%Y-%m-%dT%H:%M:%SZ
}

# tmux session name of the caller when inside tmux; empty (fail-open) otherwise.
orch_graph_session() {
  [ -n "${TMUX:-}" ] || return 0
  tmux display-message -p '#S' 2>/dev/null || true
}

# No-ops kept so `export -f` lists from older callers/tests stay valid.
orch_graph_point_current() { :; }
orch_graph_archive() { :; }
orch_graph_archive_stale() { :; }

# Compat name: publish is now the write itself (via locked jq → state set).
orch_cdamux_publish_run() {
  local gf json
  orch_graph_writable || return 0
  [ -n "${ORCH_RUN_ID:-}" ] || return 0
  json="$(orch_cdamux_state_get runs "$ORCH_RUN_ID" 2>/dev/null || true)"
  [ -n "$json" ] || return 0
  orch_cdamux_publish_run_json "$json"
}

orch_graph_init() {
  export ORCH_RUN_ID="${1:-${ORCH_RUN_ID:-run-$(date -u +%Y%m%dT%H%M%SZ)}}"
  local session json repo
  orch_graph_writable || return 0
  session="$(orch_graph_session)"
  repo="$(cd "${ORCH_REPO:-.}" 2>/dev/null && pwd || printf '%s' "${ORCH_REPO:-.}")"
  json="$(jq -n \
    --arg run_id "$ORCH_RUN_ID" \
    --arg repo "$repo" \
    --arg session "$session" \
    --argjson pid "$$" \
    --arg updated "$(orch_graph_now)" \
    '{run_id:$run_id,repo:$repo,pid:$pid,nodes:[],edges:[],updated_at:$updated,status:"running"}
     + (if $session == "" then {} else {session:$session} end)')"
  orch_cdamux_publish_run_json "$json"
  if declare -F orch_log_run_start >/dev/null 2>&1; then orch_log_run_start; fi
}

# Serialize jq read-modify-write via cdamux state get/set + repo lock artefact.
# Usage: orch_graph_locked_jq --arg k v 'filter'
orch_graph_locked_jq() {
  local lock tmp rc=0 raw out
  orch_graph_writable || return 0
  [ -n "${ORCH_RUN_ID:-}" ] || return 1
  lock="$(orch_cdamux_run_lock "$ORCH_RUN_ID")" || return 1
  tmp="$(mktemp "${TMPDIR:-/tmp}/orch-graph.XXXXXX")"
  # Shared body for flock/no-flock paths (args forwarded to jq).
  # Load existing run JSON; never invent a skeleton when the file already exists
  # (a failed `state get` must not wipe nodes via publish).
  _orch_graph_rmw_load() {
    raw="$(orch_cdamux_state_get runs "$ORCH_RUN_ID" 2>/dev/null || true)"
    if [ -n "$raw" ]; then
      return 0
    fi
    local f
    f="$(orch_cdamux_run_path "$ORCH_RUN_ID" 2>/dev/null || true)"
    if [ -n "$f" ] && [ -f "$f" ]; then
      raw="$(cat "$f" 2>/dev/null || true)"
      [ -n "$raw" ] || return 1
      return 0
    fi
    raw="$(jq -n --arg id "$ORCH_RUN_ID" '{run_id:$id,nodes:[],edges:[],status:"running"}')"
  }
  _do() {
    _orch_graph_rmw_load || return 1
    if ! printf '%s' "$raw" | jq "$@" >"$tmp"; then
      rm -f "$tmp"
      return 1
    fi
    out="$(cat "$tmp")"
    rm -f "$tmp"
    orch_cdamux_publish_run_json "$out"
  }
  if command -v flock >/dev/null 2>&1; then
    export -f orch_cdamux_available orch_cdamux_state_get orch_cdamux_state_set
    export -f orch_cdamux_publish_run_json orch_cdamux_home orch_cdamux_run_path
    export -f _orch_graph_rmw_load
    (
      flock 200
      _orch_graph_rmw_load || exit 1
      if ! printf '%s' "$raw" | jq "$@" >"$tmp"; then
        rm -f "$tmp"
        exit 1
      fi
      out="$(cat "$tmp")"
      rm -f "$tmp"
      orch_cdamux_publish_run_json "$out"
    ) 200>"$lock" || rc=$?
  else
    _do "$@" || rc=$?
  fi
  return "$rc"
}

# Mark run finished (ok|blocked); status lives under CDAMUX_HOME (no archive move).
# Always attempts parent run-end msg when CDAMUX_AGENT_ID is set (ADR-011 §5 / #253).
# `interrupted [reason]` (crash / Ctrl-C): run blocked, parent msg kind error.
orch_graph_finish() {
  local outcome="${1:-ok}" reason="${2:-}" status kind=report
  # Drop the heartbeat before the run-end line (ADR-020: it does not replace it).
  if declare -F orch_heartbeat_stop >/dev/null 2>&1; then
    orch_heartbeat_stop || true
  fi
  case "$outcome" in
    ok|done|success) status="ok";;
    interrupted) status="blocked"; kind=error;;
    *) status="blocked";;
  esac
  ORCH_RUN_FINISHED=1
  if orch_graph_writable && [ -n "${ORCH_RUN_ID:-}" ]; then
    orch_graph_locked_jq \
      --arg status "$status" \
      --arg ended "$(orch_graph_now)" \
      --arg updated "$(orch_graph_now)" \
      '.status = $status | .ended_at = $ended | .updated_at = $updated'
  fi
  if declare -F orch_log_run_end >/dev/null 2>&1; then orch_log_run_end "$status" "$reason"; fi
  orch_cdamux_parent_msg_run_end "$status" "$kind" "$reason"
}

# Warn when worker-result.json is missing or lacks required fields (issue/status/checks).
orch_worker_result_warn() {
  local wt="$1"
  local f="$wt/.orch/worker-result.json"
  if [ ! -f "$f" ]; then
    printf 'orch: warn: missing %s (integrator/graph fan-in weaker)\n' "$f" >&2
    return 0
  fi
  if ! command -v jq >/dev/null 2>&1; then
    return 0
  fi
  if ! jq -e '(.issue | type == "number") and (.status == "done" or .status == "blocked") and (.checks == "green" or .checks == "red" or .checks == "none")' "$f" >/dev/null 2>&1; then
    printf 'orch: warn: %s missing required fields (issue, status, checks)\n' "$f" >&2
  fi
}

# orch_graph_upsert_node ID kind phase status message [parent] [agent]
# Non-empty `agent`: attach cli/model/effort/tier of the last orch_agent_run call.
orch_graph_upsert_node() {
  local id="$1" kind="$2" phase="$3" status="$4" msg="$5"
  local parent="${6:-}" agent="${7:-}"
  if ! orch_graph_writable; then
    return 0
  fi
  [ -n "${ORCH_RUN_ID:-}" ] || orch_graph_init
  # Init only when the run file is absent. A failed `state get` must not call
  # orch_graph_init (that republishes an empty skeleton and wipes other nodes).
  local run_file
  run_file="$(orch_cdamux_run_path "$ORCH_RUN_ID" 2>/dev/null || true)"
  if [ -z "$run_file" ] || [ ! -f "$run_file" ]; then
    orch_graph_init "$ORCH_RUN_ID"
  fi
  orch_graph_locked_jq \
    --arg id "$id" \
    --arg kind "$kind" \
    --arg phase "$phase" \
    --arg status "$status" \
    --arg msg "$msg" \
    --arg parent "$parent" \
    --arg agent "$agent" \
    --arg cli "${ORCH_AGENT_CLI:-}" \
    --arg model "${ORCH_AGENT_MODEL:-}" \
    --arg effort "${ORCH_AGENT_EFFORT:-}" \
    --arg tier "${ORCH_AGENT_TIER:-}" \
    --arg updated "$(orch_graph_now)" \
    '
      .updated_at = $updated
      | .nodes = (
          [(.nodes // [])[] | select(.id != $id)]
          + [{
              id: $id,
              kind: $kind,
              phase: $phase,
              status: $status,
              message: $msg,
              parent: (if $parent == "" then null else $parent end)
            }
            + (if $agent == "" then {}
               else {cli:$cli, model:$model, effort:$effort, tier:$tier}
                 | map_values(if . == "" then null else . end) end)]
        )
    '
}

# orch_graph_add_edge FROM TO TYPE
orch_graph_add_edge() {
  local from="$1" to="$2" etype="${3:-depends}"
  if ! orch_graph_writable || [ -z "${ORCH_RUN_ID:-}" ]; then
    return 0
  fi
  if ! orch_cdamux_state_get runs "$ORCH_RUN_ID" >/dev/null 2>&1; then
    return 0
  fi
  orch_graph_locked_jq \
    --arg from "$from" \
    --arg to "$to" \
    --arg type "$etype" \
    --arg updated "$(orch_graph_now)" \
    '
      .updated_at = $updated
      | .edges = (
          [(.edges // [])[] | select(.from != $from or .to != $to or .type != $type)]
          + [{from:$from,to:$to,type:$type}]
        )
    '
}

# Bound for a silent graph implement or graph fix (ADR-020).
# Default 900s matches the 2026-12-03 run that wrote no log bytes for ~45 min.
# Not the ADR-011 reminder for a worker that is already blocked.
# Tests set a fraction of a second. Anything that is not a number falls back to 900.
orch_silent_graph_secs() {
  local s="${ORCH_SILENT_GRAPH_SECS:-900}"
  case "$s" in
    ''|*[!0-9.]*|*.*.*|.*) printf '900\n' ;;
    *) printf '%s\n' "$s" ;;
  esac
}

# Milliseconds since epoch. BSD/macOS date prints a literal "N" for %N, which
# used to drop the clock to whole seconds: a 0.8s bound then tripped anywhere in
# 0-1s. Order: bash 5 EPOCHREALTIME, GNU date, perl, whole seconds.
# Test hook: ORCH_EPOCH_MS_CMD (an executable) replaces the clock, so a test can
# drive time itself instead of racing the host.
orch_epoch_ms() {
  local n
  if [ -n "${ORCH_EPOCH_MS_CMD:-}" ]; then
    "$ORCH_EPOCH_MS_CMD"
    return
  fi
  if [ -n "${EPOCHREALTIME:-}" ]; then
    n="${EPOCHREALTIME/[.,]/}"
    printf '%s\n' "${n%???}"
    return
  fi
  n="$(date +%s%3N 2>/dev/null || true)"
  case "$n" in
    ''|*[!0-9]*)
      n="$(perl -MTime::HiRes=time -e 'printf "%d\n", time()*1000' 2>/dev/null || true)"
      case "$n" in
        ''|*[!0-9]*) printf '%s000\n' "$(date +%s)" ;;
        *) printf '%s\n' "$n" ;;
      esac
      ;;
    *) printf '%s\n' "$n" ;;
  esac
}

# 0 while pid is running. Zombies count as stopped so a dead child cannot spin the poll.
orch_child_running() {
  local pid="$1" st
  kill -0 "$pid" 2>/dev/null || return 1
  st="$(ps -o stat= -p "$pid" 2>/dev/null | awk 'NR==1 { print $1 }')"
  case "$st" in
    Z*) return 1 ;;
  esac
  return 0
}

# Log size and pane bytes (tmux history + visible text) for worker $1, printed
# as two integers. Missing log or pane is 0. Kept apart: history can shrink
# while the log grows, and a sum would look like silence.
orch_graph_activity_bytes() {
  local wid="$1" log n=0 pane=0 hb vis s
  log="${ORCH_REPO:-.}/.orch/run/${wid}.log"
  if declare -F orch_tmux_log >/dev/null 2>&1; then
    log="$(orch_tmux_log "$wid")"
  fi
  if [ -f "$log" ]; then
    n="$(wc -c <"$log" | tr -d ' ')"
  fi
  case "$n" in ''|*[!0-9]*) n=0 ;; esac
  if declare -F orch_tmux_on >/dev/null 2>&1 && orch_tmux_on \
    && declare -F orch_tmux_session >/dev/null 2>&1; then
    s="$(orch_tmux_session "$wid")"
    if tmux has-session -t "=$s:" 2>/dev/null; then
      hb="$(tmux display-message -p -t "=$s:" '#{history_bytes}' 2>/dev/null || true)"
      case "$hb" in ''|*[!0-9]*) hb=0 ;; esac
      vis="$(tmux capture-pane -p -J -t "=$s:" 2>/dev/null || true)"
      pane=$((hb + ${#vis}))
    fi
  fi
  printf '%s %s\n' "$n" "$pane"
}

# 0 when a file under worktree $1 changed after marker $2, then moves the marker to
# now. `claude -p` prints nothing until it exits, so a working agent adds no log or
# pane bytes: its edits are the only sign of life (#673, run 20261218T235203Z).
orch_graph_worktree_active() {
  local wt="$1" mark="$2" hit
  [ -d "$wt" ] || return 1
  hit="$(find "$wt" \( -name .git -o -name node_modules -o -name target \
    -o -name dist -o -name .nuxt -o -name .venv \) -prune \
    -o -type f -newer "$mark" -print -quit 2>/dev/null || true)"
  [ -n "$hit" ] || return 1
  touch "$mark"
}

# One parent kind=error for this implement/fix iteration. A second call in the
# same iteration does not send again (ADR-020). Sets ORCH_SILENT_REASON.
orch_graph_silence_report() {
  local wid="$1" phase="$2" iter="$3" bound="$4" max="$5"
  local dir marker reason
  dir="${ORCH_REPO:-.}/.orch/run"
  mkdir -p "$dir"
  reason="silent graph ${phase} ${iter}/${max} (${bound}s)"
  ORCH_SILENT_REASON="$reason"
  marker="$dir/${ORCH_RUN_ID:-run}.${wid}.silent.${phase}.${iter}"
  [ -f "$marker" ] && return 0
  : >"$marker"
  if declare -F orch_cdamux_parent_report >/dev/null 2>&1; then
    orch_cdamux_parent_report "$wid" "$reason"
  fi
}

# TERM pid and its children. The agent stays in orch's process group so a
# run-level SIGTERM still reaches it (orch.sh `kill -TERM 0`).
# /proc works inside the sandbox; pgrep is the macOS fallback.
orch_kill_tree() {
  local pid="$1" child kids=""
  if [ -r "/proc/$pid/task/$pid/children" ]; then
    kids="$(cat "/proc/$pid/task/$pid/children" 2>/dev/null || true)"
  elif command -v pgrep >/dev/null 2>&1; then
    kids="$(pgrep -P "$pid" 2>/dev/null || true)"
  fi
  for child in $kids; do
    orch_kill_tree "$child"
  done
  kill -TERM "$pid" 2>/dev/null || true
}

# Stop the background agent and its tmux session, if any.
orch_graph_stop_agent() {
  local pid="$1" wid="$2" s
  if declare -F orch_tmux_on >/dev/null 2>&1 && orch_tmux_on \
    && declare -F orch_tmux_session >/dev/null 2>&1; then
    s="$(orch_tmux_session "$wid")"
    tmux kill-session -t "=$s:" 2>/dev/null || true
  fi
  orch_kill_tree "$pid"
  wait "$pid" 2>/dev/null || true
}

# Run the agent for an implement or fix phase. Poll beside it: log or pane
# growth, or a file edited in the worktree, resets the silence clock. On expiry, one report and return 6.
# A non-empty $ORCH_REPO/.orch/run/<worker-id>.steer stops this attempt and
# returns 7 (the process kill must not look like a crash). Other phases run
# the agent with no watchdog. The agent's own exit code passes through when
# it finishes inside the bound.
orch_graph_watch_agent() {
  local wt="$1" prompt="$2" phase="$3" iter="$4" max="$5"
  local wid="${ORCH_WORKER_ID:-worker}"
  local bound log rcfile mark pid start now elapsed bound_ms poll steer
  local agent_rc=0 base_log=0 base_pane=0 log_b=0 pane_b=0

  # Cleared unless this call expires or consumes a steer. Callers must not
  # treat exit 6 as silence: that code is also a possible agent status.
  ORCH_SILENT_REASON=""
  ORCH_STEER_TEXT=""

  case "$phase" in
    implement|fix) ;;
    *)
      orch_agent_run "$wt" "$prompt"
      return
      ;;
  esac

  bound="$(orch_silent_graph_secs)"
  log="${ORCH_REPO:-.}/.orch/run/${wid}.log"
  if declare -F orch_tmux_log >/dev/null 2>&1; then
    log="$(orch_tmux_log "$wid")"
  fi
  mkdir -p "$(dirname "$log")"
  touch "$log"
  rcfile="$(mktemp "${TMPDIR:-/tmp}/orch-silent-rc.XXXXXX")"
  mark="$rcfile.mark"
  touch "$mark"
  bound_ms="$(awk -v s="$bound" 'BEGIN { ms = int(s * 1000 + 0.5); if (ms < 1) ms = 1; print ms }')"
  # Short bounds (tests) need a faster sample than a 900s production wait.
  if [ "$bound_ms" -lt 2000 ]; then
    poll="$(awk -v ms="$bound_ms" 'BEGIN { p = ms / 4000; if (p < 0.02) p = 0.02; if (p > 0.05) p = 0.05; printf "%.3f", p }')"
  else
    poll=0.2
  fi

  read -r base_log base_pane <<<"$(orch_graph_activity_bytes "$wid")"
  case "$base_log" in ''|*[!0-9]*) base_log=0 ;; esac
  case "$base_pane" in ''|*[!0-9]*) base_pane=0 ;; esac
  start="$(orch_epoch_ms)"
  (
    set +e
    rc=1
    trap 'printf "%s\n" "$rc" >"$rcfile"' EXIT
    if [ -n "${ORCH_WORKER_ID:-}" ] && declare -F orch_tmux_on >/dev/null 2>&1 && orch_tmux_on; then
      ORCH_ROLE="${ORCH_ROLE:-worker}" orch_agent_run "$wt" "$prompt"
      rc=$?
    else
      ORCH_ROLE="${ORCH_ROLE:-worker}" orch_agent_run "$wt" "$prompt" 2>&1 | tee -a "$log"
      rc=${PIPESTATUS[0]}
    fi
    exit "$rc"
  ) &
  pid=$!

  while [ ! -s "$rcfile" ]; do
    if ! orch_child_running "$pid"; then
      wait "$pid" 2>/dev/null || true
      break
    fi
    read -r log_b pane_b <<<"$(orch_graph_activity_bytes "$wid")"
    case "$log_b" in ''|*[!0-9]*) log_b=0 ;; esac
    case "$pane_b" in ''|*[!0-9]*) pane_b=0 ;; esac
    # Either counter growing resets the clock. A shrink is the new baseline,
    # so the next byte of log or pane still counts after history is trimmed.
    if [ "$log_b" -gt "$base_log" ] || [ "$pane_b" -gt "$base_pane" ]; then
      start="$(orch_epoch_ms)"
    fi
    base_log=$log_b
    base_pane=$pane_b
    # Parent correction while print mode is still inside the CLI. One file,
    # consumed here. Return 7 before the exit code is read: the kill would
    # otherwise be "agent exited" (infra).
    steer="${ORCH_REPO:-.}/.orch/run/${wid}.steer"
    if [ -s "$steer" ]; then
      ORCH_STEER_TEXT="$(cat "$steer" 2>/dev/null || true)"
      rm -f "$steer"
      if [ -n "$ORCH_STEER_TEXT" ]; then
        orch_graph_stop_agent "$pid" "$wid"
        rm -f "$rcfile" "$mark"
        return 7
      fi
    fi
    now="$(orch_epoch_ms)"
    # Queued on the host heavy lock: those seconds are not silence (#637).
    if declare -F orch_heavy_clock_paused >/dev/null 2>&1 && orch_heavy_clock_paused; then
      start="$now"
    fi
    elapsed=$((now - start))
    if [ "$elapsed" -ge "$bound_ms" ]; then
      # The poll itself can outlast a short bound on a loaded host: an agent that
      # exited meanwhile is finished, never silent. Its exit code is read below.
      if [ -s "$rcfile" ] || ! orch_child_running "$pid"; then
        break
      fi
      # Quiet log and pane, but the agent is editing the worktree: not silent.
      if orch_graph_worktree_active "$wt" "$mark"; then
        start="$(orch_epoch_ms)"
        continue
      fi
      orch_graph_silence_report "$wid" "$phase" "$iter" "$bound" "$max"
      orch_graph_stop_agent "$pid" "$wid"
      rm -f "$rcfile" "$mark"
      return 6
    fi
    sleep "$poll"
  done
  wait "$pid" 2>/dev/null || true
  if [ -s "$rcfile" ]; then
    agent_rc="$(cat "$rcfile")"
  fi
  rm -f "$rcfile" "$mark"
  case "$agent_rc" in ''|*[!0-9]*) agent_rc=1 ;; esac
  return "$agent_rc"
}

# infra or quality for a loop failure string. Agent crashes are infra: a missing
# tool, a refused permission, or a CLI that exited is not a reason to change model.
# Product verify and grounding failures are quality. ADR-024.
orch_loop_failure_kind() {
  case "$1" in
    "agent exited "*) printf 'infra\n' ;;
    *) printf 'quality\n' ;;
  esac
}

# The worker loop (orch_loop_worker delegates here): implement/fix nodes + verify +
# grounding verifier. Graph writes are no-ops when ORCH_GRAPH=0 (--no-graph).
orch_graph_worker() {
  local wt="$1" prompt="$2"
  local max="${ORCH_MAX_ITER:-10}" i=1
  local agent_rc verify_rc vcmd wid="${ORCH_WORKER_ID:-worker}"
  local role="${ORCH_ROLE:-worker}" fail reason vclass quality_retries=0 steer_used=0 kind
  local node_prefix="worker-${wid}"
  local base_prompt="$prompt" vlog="$wt/.orch/verify.log"

  # The steer file is read only while an implement/fix agent runs. One written
  # outside that window (verify, grounding, review gate) is dropped here so it
  # cannot hit a relaunch of the same worker id (ADR-024).
  rm -f "${ORCH_REPO:-.}/.orch/run/${wid}.steer" 2>/dev/null || true

  orch_graph_upsert_node "$node_prefix" worker pending queued "worker $wid" ""
  orch_graph_add_edge "integrator" "$node_prefix" aggregates

  while [ "$i" -le "$max" ]; do
    # Maintainer merged mid-run: stop before another implement/fix push (#374).
    if [ -n "${ORCH_WORKER_BRANCH:-}" ] && type orch_pr_state >/dev/null 2>&1; then
      case "$(orch_pr_state "$ORCH_WORKER_BRANCH")" in
        MERGED)
          orch_graph_upsert_node "$node_prefix" worker done done "merged by maintainer" ""
          if type orch_progress_set >/dev/null 2>&1 && [ -n "${ORCH_WORKER_ID:-}" ]; then
            orch_progress_set "$ORCH_WORKER_ID" done "merged by maintainer"
          else
            printf 'done: merged by maintainer\n' >&2
          fi
          return 0
          ;;
      esac
    fi

    local phase="implement"
    [ "$i" -gt 1 ] && phase="fix"
    local agent_node="${node_prefix}-${phase}-${i}"

    orch_graph_upsert_node "$agent_node" agent "$phase" running "iter ${i}/${max}" "$node_prefix"
    orch_graph_add_edge "$node_prefix" "$agent_node" step

    if type orch_progress_set >/dev/null 2>&1 && [ -n "${ORCH_WORKER_ID:-}" ]; then
      orch_progress_set "$ORCH_WORKER_ID" agent "graph ${phase} ${i}/${max}"
    else
      printf 'orch loop iter %s/%s (%s)\n' "$i" "$max" "$phase" >&2
    fi

    rm -f "$wt/.orch/agent-ok" 2>/dev/null || true
    agent_rc=0
    # pr-fix runs this same loop with ORCH_ROLE=pr-fix (orch.sh).
    # Silence during implement/fix is blocked (ADR-020), not an agent failure.
    # The reason is set only on expiry, so an agent that exits 6 is a normal failure.
    # rc 7 is a steer file: one same-tier continuation. A kill is not infra.
    ORCH_ROLE="$role" orch_graph_watch_agent "$wt" "$prompt" "$phase" "$i" "$max" || agent_rc=$?
    if [ -n "${ORCH_SILENT_REASON:-}" ]; then
      fail="$ORCH_SILENT_REASON"
      orch_graph_upsert_node "$agent_node" agent "$phase" failed "$fail" "$node_prefix" agent
      orch_graph_upsert_node "$node_prefix" worker blocked blocked "$fail" ""
      if type orch_progress_set >/dev/null 2>&1 && [ -n "${ORCH_WORKER_ID:-}" ]; then
        orch_progress_set "$ORCH_WORKER_ID" blocked "$fail"
      else
        printf 'blocked: %s\n' "$fail" >&2
      fi
      return 6
    fi

    # Keyed off the consumed steer text, like rc 6 above: an agent that exits 7
    # on its own is a crash (infra), not a steer.
    if [ "$agent_rc" -eq 7 ] && [ -n "${ORCH_STEER_TEXT:-}" ]; then
      if [ "$steer_used" -ge 1 ]; then
        reason="steered twice; parent decides"
        orch_graph_upsert_node "$agent_node" agent "$phase" failed "$reason" "$node_prefix" agent
        orch_graph_upsert_node "$node_prefix" worker blocked blocked "$reason" ""
        if type orch_progress_set >/dev/null 2>&1 && [ -n "${ORCH_WORKER_ID:-}" ]; then
          orch_progress_set "$ORCH_WORKER_ID" blocked "$reason"
        else
          printf 'blocked: %s\n' "$reason" >&2
        fi
        return 4
      fi
      steer_used=$((steer_used + 1))
      # Same file the next iteration feeds the CLI. Not a quality retry.
      printf '\n\n## Correction\n%s\n' "$ORCH_STEER_TEXT" >>"$prompt"
      orch_graph_upsert_node "$agent_node" agent "$phase" retry "steered" "$node_prefix" agent
      if type orch_progress_set >/dev/null 2>&1 && [ -n "${ORCH_WORKER_ID:-}" ]; then
        orch_progress_set "$ORCH_WORKER_ID" agent "steered, same tier (${i}/${max})"
      else
        printf 'orch loop: steered (iter %s/%s)\n' "$i" "$max" >&2
      fi
      # A steer is not an iteration: it must not eat the last one (ORCH_MAX_ITER=1
      # in the review-fix run), and steer_used already caps it at one per run.
      continue
    fi

    orch_graph_upsert_node "$agent_node" agent "$phase" done "agent exit $agent_rc" "$node_prefix" agent

    if [ "$agent_rc" -ne 0 ] && [ ! -f "$wt/.orch/agent-ok" ]; then
      # A crashed agent fails the iteration (M11): verify on an untouched tree would pass.
      # `.orch/agent-ok` lets an agent whose CLI exits non-zero after real work vouch for it.
      fail="agent exited $agent_rc"
      orch_graph_upsert_node "$node_prefix" worker "$phase" retry "$fail (iter $i)" ""
      if [ -n "${ORCH_WORKER_ID:-}" ] && type orch_progress_set >/dev/null 2>&1; then
        orch_progress_set "$ORCH_WORKER_ID" agent "retry after agent fail (${i}/${max})"
      else
        printf 'orch loop: %s (iter %s/%s)\n' "$fail" "$i" "$max" >&2
      fi
    else
      local verify_node="${node_prefix}-verify-${i}"
      orch_graph_upsert_node "$verify_node" verify verify running "running verify" "$node_prefix"
      orch_graph_add_edge "$agent_node" "$verify_node" step

      if ! vcmd="$(orch_resolve_verify "$wt" worker)"; then
        orch_graph_upsert_node "$verify_node" verify verify failed "no verify command" "$node_prefix"
        orch_graph_upsert_node "$node_prefix" worker blocked blocked "$ORCH_NO_VERIFY_REASON" ""
        if type orch_progress_set >/dev/null 2>&1 && [ -n "${ORCH_WORKER_ID:-}" ]; then
          orch_progress_set "$ORCH_WORKER_ID" blocked "$ORCH_NO_VERIFY_REASON"
        else
          printf 'blocked: %s\n' "$ORCH_NO_VERIFY_REASON" >&2
        fi
        return 3
      fi
      if type orch_progress_set >/dev/null 2>&1 && [ -n "${ORCH_WORKER_ID:-}" ]; then
        orch_progress_set "$ORCH_WORKER_ID" verify "${vcmd%%$'\n'*}"
      fi

      mkdir -p "$wt/.orch"
      orch_run_verify "$wt" worker 2>&1 | tee "$vlog" >&2
      verify_rc="${PIPESTATUS[0]}"
      # verify-pr once the slice is green, before this loop returns (the PR
      # step is after that). Skip when undeclared so a lone verify: is not run twice.
      if [ "$verify_rc" -eq 0 ] && [ -z "${ORCH_VERIFY:-}" ] \
        && orch_verify_level_declared "$wt" pr; then
        vcmd="$(orch_resolve_verify "$wt" pr)"
        if type orch_progress_set >/dev/null 2>&1 && [ -n "${ORCH_WORKER_ID:-}" ]; then
          orch_progress_set "$ORCH_WORKER_ID" verify "${vcmd%%$'\n'*}"
        fi
        orch_run_verify "$wt" pr 2>&1 | tee "$vlog" >&2
        verify_rc="${PIPESTATUS[0]}"
      fi
      if [ "$verify_rc" -eq 0 ]; then
        orch_graph_upsert_node "$verify_node" verify verify done "verify ok" "$node_prefix"

        # Default on (ADR-006): the grounding verifier is part of the gate.
        case "${ORCH_GRAPH_VERIFY:-1}" in
          1|on|true|yes)
            if orch_graph_verifier_pass "$wt" "$node_prefix"; then
              orch_graph_upsert_node "$node_prefix" worker done done "verify + grounding ok" ""
              [ -n "${ORCH_WORKER_ID:-}" ] || printf 'verify ok\n' >&2
              return 0
            fi
            fail="grounding verifier failed"
            orch_graph_upsert_node "$node_prefix" worker verify blocked "$fail" ""
            # Retry with the verifier's reasons instead of re-sending the same prompt blind.
            if type orch_verifier_retry_prompt >/dev/null 2>&1; then
              prompt="$(orch_verifier_retry_prompt "$base_prompt" "$wt")"
            fi
            [ -n "${ORCH_WORKER_ID:-}" ] || printf 'orch loop: grounding verifier failed (iter %s/%s)\n' "$i" "$max" >&2
            ;;
          *)
            orch_graph_upsert_node "$node_prefix" worker done done "verify ok" ""
            [ -n "${ORCH_WORKER_ID:-}" ] || printf 'verify ok\n' >&2
            return 0
            ;;
        esac
      else
        fail="verify failed"
        vclass="product"
        if type orch_verify_failure_class >/dev/null 2>&1; then
          vclass="$(orch_verify_failure_class "$vcmd" "$vlog")" || vclass="product"
        fi
        case "$vclass" in
          product|"")
            orch_graph_upsert_node "$verify_node" verify verify failed "$fail" "$node_prefix"
            orch_graph_upsert_node "$node_prefix" worker verify retry "verify failed iter $i" ""
            # Retry with the failing output instead of re-sending the same prompt blind.
            if type orch_verify_retry_prompt >/dev/null 2>&1; then
              prompt="$(orch_verify_retry_prompt "$base_prompt" "$wt" "$vlog")"
            fi
            ;;
          *)
            # Host lab is not a product bug (ADR-020): no graph-fix hop.
            fail="verify blocked: $vclass"
            orch_graph_upsert_node "$verify_node" verify verify failed "$fail" "$node_prefix"
            orch_graph_upsert_node "$node_prefix" worker blocked blocked "$fail" ""
            if type orch_cdamux_parent_report >/dev/null 2>&1; then
              orch_cdamux_parent_report "$wid" "$vclass"
            fi
            if type orch_progress_set >/dev/null 2>&1 && [ -n "${ORCH_WORKER_ID:-}" ]; then
              orch_progress_set "$ORCH_WORKER_ID" blocked "$fail"
            else
              printf 'blocked: %s\n' "$fail" >&2
            fi
            return 5
            ;;
        esac
      fi
    fi
    # ADR-024: never raise the tier here. An agent crash is infra and stops.
    # A product verify or grounding failure (host-lab already returned) gets one
    # same-tier retry, then stops so the parent can pick the next tier.
    kind="$(orch_loop_failure_kind "$fail")"
    if [ "$kind" = infra ] || [ "$quality_retries" -ge 1 ]; then
      if [ "$kind" = infra ]; then
        reason="infra: $fail"
      else
        reason="quality: $fail; parent decides the next tier"
      fi
      orch_graph_upsert_node "$node_prefix" worker blocked blocked "$reason" ""
      if type orch_progress_set >/dev/null 2>&1 && [ -n "${ORCH_WORKER_ID:-}" ]; then
        orch_progress_set "$ORCH_WORKER_ID" blocked "$reason"
      else
        printf 'blocked: %s\n' "$reason" >&2
      fi
      return 4
    fi
    quality_retries=$((quality_retries + 1))
    i=$((i + 1))
  done

  # Only reachable with no iteration left (ORCH_MAX_ITER=1): same reason text as
  # the quality block above, rc stays 1.
  orch_graph_upsert_node "$node_prefix" worker blocked blocked "quality: ${fail:-max iter exhausted}; parent decides the next tier" ""
  [ -n "${ORCH_WORKER_ID:-}" ] || printf 'blocked\n' >&2
  return 1
}

orch_graph_verifier_pass() {
  local wt="$1" parent="$2"
  local prompts="${ORCH_PROMPTS_DIR:-}"
  local tpl="$prompts/verifier.md"
  local vprompt="$wt/.orch/verifier-prompt.md"
  local plan="none"

  local p repo="${ORCH_REPO:-$wt}" wid="${ORCH_WORKER_ID:-0}"
  # Worktree first: it holds the fetched default branch; the checkout may be stale (H6).
  p="$(orch_layout_find plans "PLAN-${wid}-*.md" "$wt" "$repo")"
  [ -n "$p" ] && plan="$p"
  # Fast lane: no plan, the agent brief is the contract.
  [ "$plan" = none ] && [ -f "$wt/.orch/brief.md" ] && plan="$wt/.orch/brief.md"

  # Fail closed (ADR-006): no verifier prompt means no grounding check, never a pass.
  if [ ! -f "$tpl" ]; then
    printf 'orch: verifier prompt missing (%s); grounding not checked, failing\n' "$tpl" >&2
    return 1
  fi
  orch_resolve_context "$repo" "$wid"
  orch_render_prompt "$tpl" "$vprompt" \
    "WORKTREE=$wt" \
    "ISSUE=${ORCH_WORKER_ID:-N/A}" \
    "PLAN_PATH=$plan" \
    "DEFAULT_BRANCH=$(orch_base_branch_name)" \
    "CONSTRAINTS=$ORCH_CONSTRAINTS"

  local vnode="${parent}-verifier"
  orch_graph_upsert_node "$vnode" verifier grounding running "checking plan/ADR" "$parent"
  orch_graph_add_edge "$parent" "$vnode" step

  # Markers from a previous pass (review fix, reused worktree) must not decide this one.
  rm -f "$wt/.orch/agent-ok" "$wt/.orch/verifier-ok" "$wt/.orch/verifier-fail" 2>/dev/null || true
  # Empty ORCH_TIER: the worker's task or parent-set tier must not leak into the verifier (ADR-010).
  if ORCH_TIER= ORCH_ROLE=verifier orch_agent_run "$wt" "$vprompt"; then
    if [ -f "$wt/.orch/verifier-ok" ]; then
      orch_graph_upsert_node "$vnode" verifier grounding done "grounded" "$parent" agent
      return 0
    fi
  fi
  orch_graph_upsert_node "$vnode" verifier grounding failed "not grounded" "$parent" agent
  return 1
}

# Throwaway checkout the integrator runs in: never the maintainer's checkout (ADR-019).
orch_integrator_worktree_path() {
  printf '%s/.orch/worktrees/integrator-%s\n' "$ORCH_REPO" "${ORCH_RUN_ID:-run}"
}

# Run the integrator on prompt $1 in a detached worktree of HEAD; copy its report and
# ok marker back to $ORCH_REPO/.orch, then remove the worktree.
orch_integrator_agent_run() {
  local wt rc=0 f
  wt="$(orch_integrator_worktree_path)"
  git -C "$ORCH_REPO" worktree remove --force "$wt" 2>/dev/null || true
  mkdir -p "$(dirname "$wt")"
  git -C "$ORCH_REPO" worktree add -q --detach "$wt" HEAD || return 1
  export ORCH_WT="$wt"
  ORCH_ROLE=integrator orch_agent_run "$wt" "$1" || rc=$?
  for f in integrator-report.md integrator-ok; do
    [ ! -e "$wt/.orch/$f" ] || cp "$wt/.orch/$f" "$ORCH_REPO/.orch/$f"
  done
  git -C "$ORCH_REPO" worktree remove --force "$wt" 2>/dev/null || true
  return "$rc"
}

# Run integrator agent after parallel workers (OpenClaw-style synthesize).
orch_graph_integrator_run() {
  local ids=("$@")
  local gf prompts="$ORCH_PROMPTS_DIR"
  local tpl="$prompts/integrator.md"
  local out="$ORCH_REPO/.orch/integrator-prompt.md"
  # A report left by an earlier run must not be sent as this run's result.
  rm -f "$ORCH_REPO/.orch/integrator-report.md"
  local summaries="" id path wt

  [ "${#ids[@]}" -ge 1 ] || return 0
  case "${ORCH_GRAPH_INTEGRATOR:-auto}" in
    0|off|false|no)
      orch_graph_upsert_node integrator integrator skipped skipped "ORCH_GRAPH_INTEGRATOR off" ""
      return 0
      ;;
    auto)
      if [ "${#ids[@]}" -lt 2 ]; then
        orch_graph_upsert_node integrator integrator skipped skipped "single issue — no synthesize" ""
        return 0
      fi
      ;;
  esac

  orch_graph_upsert_node integrator integrator synthesize running "collecting worker outputs" ""
  for id in "${ids[@]}"; do
    path="$(orch_worktree_path "$ORCH_REPO" "$id" "issue-$id")"
    wt="$path"
    if [ -f "$wt/.orch/worker-result.json" ]; then
      summaries="${summaries}
--- worker #${id} ---
$(cat "$wt/.orch/worker-result.json")
"
    elif [ -f "$ORCH_REPO/.orch/run/${id}.status" ]; then
      summaries="${summaries}
--- worker #${id} ---
$(cat "$ORCH_REPO/.orch/run/${id}.status")
"
    fi
    orch_graph_add_edge integrator "worker-${id}" aggregates
  done

  if [ ! -f "$tpl" ]; then
    orch_graph_upsert_node integrator integrator synthesize done "no integrator template" ""
    return 0
  fi

  orch_render_prompt "$tpl" "$out" \
    "REPO_ROOT=$(orch_integrator_worktree_path)" \
    "WORKER_SUMMARIES=see below"

  {
    cat "$out"
    printf '\n\n## Worker payloads\n%s\n' "$summaries"
  } >"$out"

  export ORCH_WORKER_ID=""
  if orch_integrator_agent_run "$out"; then
    orch_graph_upsert_node integrator integrator synthesize done "synthesis complete" "" agent
    return 0
  fi
  orch_graph_upsert_node integrator integrator synthesize failed "integrator agent failed" "" agent
  return 1
}

# Normalize path prefix for overlap checks (trailing slash, no leading ./).
orch_graph_norm_path() {
  local p="${1%/}"
  p="${p#./}"
  printf '%s/\n' "$p"
}

# Return 0 when two normalized path prefixes overlap.
orch_graph_paths_overlap() {
  local a b
  a="$(orch_graph_norm_path "$1")"
  b="$(orch_graph_norm_path "$2")"
  case "$a" in "$b"*) return 0;; esac
  case "$b" in "$a"*) return 0;; esac
  return 1
}

# Exit 1 if any task path overlaps another (cross-task).
orch_graph_plan_validate_disjoint() {
  local plan_file="$1"
  local n i j pi pj paths_i paths_j
  n="$(jq '.tasks | length' "$plan_file")"
  i=0
  while [ "$i" -lt "$n" ]; do
    j=$((i + 1))
    while [ "$j" -lt "$n" ]; do
      while IFS= read -r pi; do
        [ -n "$pi" ] || continue
        while IFS= read -r pj; do
          [ -n "$pj" ] || continue
          if orch_graph_paths_overlap "$pi" "$pj"; then
            printf 'graph-plan: path overlap task %s vs %s: %s / %s\n' \
              "$(jq -r ".tasks[$i].id" "$plan_file")" \
              "$(jq -r ".tasks[$j].id" "$plan_file")" "$pi" "$pj" >&2
            return 1
          fi
        done < <(jq -r ".tasks[$j].paths[]?" "$plan_file")
      done < <(jq -r ".tasks[$i].paths[]?" "$plan_file")
      j=$((j + 1))
    done
    i=$((i + 1))
  done
  return 0
}

# Exit 1 if a task `tier` is not small|medium|large|xxl.
orch_graph_plan_validate_tiers() {
  local bad
  bad="$(jq -r '.tasks[] | select(has("tier") and (.tier | IN("small","medium","large","xxl") | not)) | "\(.id // "?"): \(.tier)"' "$1")"
  [ -z "$bad" ] && return 0
  printf 'graph-plan: tier must be small, medium, large or xxl (task %s)\n' "$(paste -sd, - <<<"$bad")" >&2
  return 1
}

# 1 = run tasks in parallel when paths are disjoint; 0 = always sequential.
orch_graph_plan_wants_parallel() {
  case "${ORCH_GRAPH_PLAN_PARALLEL:-auto}" in
    0|off|false|no|sequential) return 1;;
    1|on|true|yes|parallel) return 0;;
    auto)
      orch_graph_plan_validate_disjoint "$1"
      ;;
    *) return 1;;
  esac
}

# Files changed in WT since BASE (commits + tracked/untracked edits), minus .orch/.
orch_graph_changed_files() {
  local wt="$1" base="$2"
  {
    git -C "$wt" diff --name-only "$base" HEAD 2>/dev/null
    git -C "$wt" status --porcelain -uall 2>/dev/null | cut -c4- | sed 's/.* -> //'
  } | { grep -v '^\.orch/' || true; } | sort -u
}

# Return 0 when FILE matches one of the path prefixes/globs given after it.
orch_graph_path_allowed() {
  local f="$1" p
  shift
  for p in "$@"; do
    p="${p%/}"
    # shellcheck disable=SC2254
    case "$f" in $p|$p/*) return 0;; esac
  done
  return 1
}

# Print files changed since BASE that fall outside task I's `paths` (empty = ok).
# BASELINE = files already dirty before the task. In parallel mode the worktree
# is shared, so other tasks' paths are tolerated (the writer cannot be told apart).
orch_graph_paths_violations() {
  local plan_file="$1" i="$2" wt="$3" base="$4" baseline="$5" parallel="${6:-0}"
  local own=() other=() f
  mapfile -t own < <(jq -r ".tasks[$i].paths[]?" "$plan_file")
  [ "${#own[@]}" -gt 0 ] || return 0
  if [ "$parallel" = 1 ]; then
    mapfile -t other < <(jq -r --argjson i "$i" '.tasks | to_entries[] | select(.key != $i) | .value.paths[]?' "$plan_file")
  fi
  while IFS= read -r f; do
    [ -n "$f" ] || continue
    grep -qxF -- "$f" <<<"$baseline" && continue
    orch_graph_path_allowed "$f" "${own[@]}" && continue
    if [ "${#other[@]}" -gt 0 ] && orch_graph_path_allowed "$f" "${other[@]}"; then
      continue
    fi
    printf '%s\n' "$f"
  done < <(orch_graph_changed_files "$wt" "$base")
}

# rc 6 already wrote blocked|<reason> on the task worker. Keep that reason on
# the task node and the issue. Do not replace it with "agent failed".
# Report first: blocked progress maps to kind=error, and the shared marker
# makes that second send a no-op (ADR-020).
orch_graph_keep_silent() {
  local issue="$1" tid="$2" line msg
  line="$(cat "$(orch_progress_dir)/task-${tid}.status" 2>/dev/null || true)"
  case "$line" in
    blocked|*) msg="${line#blocked|}" ;;
    *) return 0 ;;
  esac
  orch_graph_upsert_node "task-${tid}" worker task blocked "$msg" ""
  orch_cdamux_parent_report "$issue" "$msg"
  orch_progress_set "$issue" blocked "$msg"
}

orch_graph_plan_run_task() {
  local plan_file="$1" path="$2" issue="$3" i="$4" parallel="${5:-0}"
  local tid body paths prompt_file rc_task base baseline bad tier task_rc=0
  tid="$(jq -r ".tasks[$i].id" "$plan_file")"
  # Optional tier of the task; the loop never raises it (ADR-024).
  tier="$(jq -r ".tasks[$i].tier // empty" "$plan_file")"
  body="$(jq -r ".tasks[$i].prompt" "$plan_file")"
  paths="$(jq -r ".tasks[$i].paths | join(\", \")" "$plan_file")"
  [ -n "$tid" ] && [ "$tid" != "null" ] || tid="task-$i"

  orch_graph_upsert_node "task-${tid}" worker task pending "queued" ""
  orch_graph_add_edge integrator "task-${tid}" aggregates

  prompt_file="$path/.orch/task-${tid}-prompt.md"
  {
    printf '# Graph plan task %s (issue #%s)\n\n' "$tid" "$issue"
    printf 'Worktree: %s\nOnly modify files under: %s\n\n' "$path" "$paths"
    printf '%s\n\n' "$body"
    printf 'Write `.orch/task-%s-result.json` when done.\n' "$tid"
  } >"$prompt_file"

  rc_task="$path/.orch/task-${tid}.rc"
  base="$(git -C "$path" rev-parse HEAD)"
  baseline="$(orch_graph_changed_files "$path" "$base")"
  export ORCH_WT="$path"
  export ORCH_WORKER_ID="task-${tid}"
  orch_progress_set "$issue" agent "task ${tid}"
  orch_sandbox_wrap bash -c "${tier:+ORCH_TIER=$tier }ORCH_WT=\"$path\" ORCH_WORKER_ID=\"task-${tid}\" ORCH_REPO=\"$ORCH_REPO\" orch_graph_worker \"$path\" \"$prompt_file\"" || task_rc=$?
  if [ "$task_rc" -ne 0 ]; then
    if [ "$task_rc" -eq 6 ]; then
      orch_graph_keep_silent "$issue" "$tid"
    else
      orch_graph_upsert_node "task-${tid}" worker task failed "agent failed" ""
    fi
    printf '%s\n' "$task_rc" >"$rc_task"
    return "$task_rc"
  fi
  bad="$(orch_graph_paths_violations "$plan_file" "$i" "$path" "$base" "$baseline" "$parallel" | paste -sd, -)"
  if [ -n "$bad" ]; then
    orch_graph_upsert_node "task-${tid}" worker task blocked "paths: $bad" ""
    printf 'graph-plan: task %s blocked, files outside paths: %s\n' "$tid" "$bad" >&2
    printf '1' >"$rc_task"
    return 1
  fi
  orch_graph_upsert_node "task-${tid}" worker task done "complete" ""
  printf '0' >"$rc_task"
  return 0
}

# Intra-issue fan-out from JSON plan (opt-in --graph-plan).
orch_graph_plan_run() {
  local plan_file="$1" issue="$2"
  # Split locals: bash expands ${slug} before assignment in the same `local` line.
  local slug="issue-$issue"
  local branch="feat/${issue}-${slug}"
  local path n i rc_dir rc_file parallel=0 max_p task_rc=0 trc

  command -v jq >/dev/null 2>&1 || {
    printf 'graph-plan: jq required\n' >&2
    return 1
  }
  [ -f "$plan_file" ] || {
    printf 'graph-plan: missing file %s\n' "$plan_file" >&2
    return 1
  }

  local plan_issue
  plan_issue="$(jq -r '.issue // empty' "$plan_file")"
  if [ -n "$plan_issue" ] && [ "$plan_issue" != "$issue" ]; then
    printf 'graph-plan: plan issue %s != --issue %s\n' "$plan_issue" "$issue" >&2
    return 1
  fi

  n="$(jq '.tasks | length' "$plan_file")"
  if [ -z "$n" ] || [ "$n" = "0" ] || [ "$n" = "null" ]; then
    printf 'graph-plan: tasks array empty\n' >&2
    return 1
  fi

  orch_graph_plan_validate_tiers "$plan_file" || return 1

  if orch_graph_plan_wants_parallel "$plan_file"; then
    parallel=1
    if ! orch_graph_plan_validate_disjoint "$plan_file"; then
      printf 'graph-plan: ORCH_GRAPH_PLAN_PARALLEL=parallel but paths overlap\n' >&2
      return 1
    fi
    printf 'graph-plan: parallel dispatch (%s tasks, disjoint paths)\n' "$n" >&2
  else
    printf 'graph-plan: sequential dispatch (%s tasks)\n' "$n" >&2
  fi

  orch_graph_init "${ORCH_RUN_ID:-graph-plan-${issue}-$(date -u +%Y%m%dT%H%M%SZ)}"
  orch_graph_upsert_node integrator integrator pending queued "graph plan tasks" ""

  path="$(orch_worktree_path "$ORCH_REPO" "$issue" "$slug")"
  rc_dir="$ORCH_REPO/.orch/run"
  mkdir -p "$rc_dir"
  rc_file="$rc_dir/${issue}.rc"

  export ORCH_WORKER_ID="$issue"
  orch_progress_set "$issue" worktree "graph-plan ${path##*/}"
  if ! orch_worktree_add "$ORCH_REPO" "$issue" "$slug" "$branch" "${ORCH_BASE:-HEAD}"; then
    orch_progress_set "$issue" blocked "worktree create failed"
    echo 1 >"$rc_file"
    return 1
  fi
  orch_worktree_bootstrap "$ORCH_REPO" "$path"
  mkdir -p "$path/.orch"

  if [ "$parallel" = 0 ]; then
    i=0
    while [ "$i" -lt "$n" ]; do
      task_rc=0
      orch_graph_plan_run_task "$plan_file" "$path" "$issue" "$i" || task_rc=$?
      if [ "$task_rc" -ne 0 ]; then
        # rc 6: keep_silent already stored the watchdog reason.
        if [ "$task_rc" -ne 6 ]; then
          orch_progress_set "$issue" blocked "graph-plan task failed"
        fi
        echo 1 >"$rc_file"
        return 1
      fi
      i=$((i + 1))
    done
  else
    max_p="${ORCH_GRAPH_PLAN_MAX_PARALLEL:-${ORCH_MAX_PARALLEL:-3}}"
    i=0
    while [ "$i" -lt "$n" ]; do
      orch_pool_slot "$max_p"
      (
        set +e
        orch_graph_plan_run_task "$plan_file" "$path" "$issue" "$i" 1
        exit $?
      ) &
      orch_pool_add $!
      i=$((i + 1))
    done
    orch_pool_drain
    i=0
    while [ "$i" -lt "$n" ]; do
      tid="$(jq -r ".tasks[$i].id" "$plan_file")"
      [ -n "$tid" ] && [ "$tid" != "null" ] || tid="task-$i"
      trc=""
      [ -f "$path/.orch/task-${tid}.rc" ] && trc="$(cat "$path/.orch/task-${tid}.rc")"
      if [ -n "$trc" ] && [ "$trc" != "0" ]; then
        if [ "$trc" != "6" ]; then
          orch_progress_set "$issue" blocked "graph-plan parallel task ${tid} failed"
        fi
        echo 1 >"$rc_file"
        return 1
      fi
      i=$((i + 1))
    done
  fi

  export ORCH_GRAPH_INTEGRATOR=1
  orch_graph_integrator_plan_run "$path" "$plan_file" || true

  touch "$path/.orch/graph-plan-complete"
  orch_progress_set "$issue" agent "graph plan done — PR/CI"
  return 0
}

orch_graph_integrator_plan_run() {
  local wt="$1" plan_file="$2"
  local summaries="" n i tid prompts="$ORCH_PROMPTS_DIR" tpl out
  tpl="$prompts/integrator.md"
  out="$ORCH_REPO/.orch/integrator-plan-prompt.md"
  n="$(jq '.tasks | length' "$plan_file")"
  i=0
  while [ "$i" -lt "$n" ]; do
    tid="$(jq -r ".tasks[$i].id" "$plan_file")"
    if [ -f "$wt/.orch/task-${tid}-result.json" ]; then
      summaries="${summaries}
--- task ${tid} ---
$(cat "$wt/.orch/task-${tid}-result.json")
"
    elif [ -f "$wt/.orch/worker-result.json" ]; then
      summaries="${summaries}
--- task ${tid} ---
$(cat "$wt/.orch/worker-result.json")
"
    fi
    orch_graph_add_edge integrator "task-${tid}" aggregates
    i=$((i + 1))
  done
  [ -f "$tpl" ] || return 0
  orch_render_prompt "$tpl" "$out" "REPO_ROOT=$(orch_integrator_worktree_path)" "WORKER_SUMMARIES=see below"
  { cat "$out"; printf '\n\n## Task payloads\n%s\n' "$summaries"; } >"$out"
  orch_integrator_agent_run "$out" || return 0
  orch_graph_upsert_node integrator integrator synthesize done "plan synthesis" "" agent
}
