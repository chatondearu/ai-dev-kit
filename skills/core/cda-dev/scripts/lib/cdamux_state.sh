#!/usr/bin/env bash
# shellcheck shell=bash
# Publish orch run/nodes/worker Agents via `cdamux state` (ADR-011 §5).
# Fail-open: missing/old cdamux → silent no-op (ADR-001). Hard-cut: no .orch graph/status (#252).

# Event log v2 writer (ADR-027): orch_log_* → `cdamux log append`.
_ORCH_LOG_LIB="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/log.sh"
# shellcheck source=log.sh
if [ -f "$_ORCH_LOG_LIB" ]; then source "$_ORCH_LOG_LIB"; fi

orch_cdamux_available() {
  command -v cdamux >/dev/null 2>&1
}

# Resolved state root (env / XDG). Empty when unset — callers must not invent a home.
orch_cdamux_home() {
  if [ -n "${CDAMUX_HOME:-}" ]; then
    printf '%s\n' "$CDAMUX_HOME"
  elif [ -n "${XDG_STATE_HOME:-}" ]; then
    printf '%s/cdamux\n' "$XDG_STATE_HOME"
  elif [ -n "${HOME:-}" ]; then
    printf '%s/.local/state/cdamux\n' "$HOME"
  fi
}

# cdamux state set KIND ID JSON — never fails the caller.
orch_cdamux_state_set() {
  local kind="$1" id="$2" json="$3"
  orch_cdamux_available || return 0
  [ -n "$id" ] || return 0
  cdamux state set "$kind" "$id" "$json" >/dev/null 2>&1 8>&- || true
}

# cdamux state get KIND ID → stdout. Returns 1 when missing/unavailable.
orch_cdamux_state_get() {
  local kind="$1" id="$2"
  orch_cdamux_available || return 1
  [ -n "$id" ] || return 1
  cdamux state get "$kind" "$id" 2>/dev/null 8>&-
}

# Product client name for Agent.client / @cdamux_agent (ADR-011 §1):
# claude|cursor|opencode|codex|antigravity. Unknown basenames pass through (tests / stubs).
orch_cdamux_agent_name() {
  local base
  base="$(command -p basename "${1}")"
  case "$base" in
    agent|cursor-agent|grok) printf 'cursor\n';;
    claude|claude-code) printf 'claude\n';;
    opencode) printf 'opencode\n';;
    codex) printf 'codex\n';;
    agy|antigravity) printf 'antigravity\n';;
    *) printf '%s\n' "$base";;
  esac
}

# Mint a-xxxxx (same shape as cdamux-core), skipping ids already under agents/ (8 tries).
# Empty when /dev/urandom is unavailable.
orch_cdamux_mint_agent_id() {
  local s home n=0
  home="$(orch_cdamux_home)"
  while [ "$n" -lt 8 ]; do
    s="$(tr -dc '0-9a-z' </dev/urandom 2>/dev/null | head -c 5)" || true
    [ "${#s}" -eq 5 ] || return 1
    [ -n "$home" ] && [ -e "$home/agents/a-$s.json" ] || { printf 'a-%s\n' "$s"; return 0; }
    n=$((n + 1))
  done
  return 1
}

# Stable agent id for orch worker $1 (cached under .orch/run/ as a work artefact).
orch_cdamux_worker_agent_id() {
  local wid="$1" dir f id
  dir="${ORCH_REPO:-.}/.orch/run"
  mkdir -p "$dir"
  f="$dir/${wid}.agent_id"
  if [ -f "$f" ]; then
    id="$(tr -d '[:space:]' <"$f")"
    [ -n "$id" ] && { printf '%s\n' "$id"; return 0; }
  fi
  id="$(orch_cdamux_mint_agent_id)" || id="a-w$(printf '%s' "$wid" | tr -c 'A-Za-z0-9' '_')"
  printf '%s\n' "$id" >"$f"
  printf '%s\n' "$id"
}

# Map orch progress phase → ADR-011 agent status.
orch_cdamux_status_from_phase() {
  case "$1" in
    done) printf 'done\n';;
    blocked) printf 'blocked\n';;
    error) printf 'error\n';;
    pending) printf 'idle\n';;
    *) printf 'working\n';;
  esac
}

# Path of runs/<id>.json under the resolved home (for readers/tests). Empty without home/id.
orch_cdamux_run_path() {
  local home id
  home="$(orch_cdamux_home)"
  id="${1:-${ORCH_RUN_ID:-}}"
  [ -n "$home" ] && [ -n "$id" ] || return 1
  id="$(printf '%s' "$id" | tr -c 'A-Za-z0-9._-' '_')"
  printf '%s/runs/%s.json\n' "$home" "$id"
}

# Lock file for run RMW (repo artefact — not a second status store).
orch_cdamux_run_lock() {
  local id="${1:-${ORCH_RUN_ID:-}}"
  [ -n "$id" ] || return 1
  id="$(printf '%s' "$id" | tr -c 'A-Za-z0-9._-' '_')"
  mkdir -p "${ORCH_REPO:-.}/.orch/run"
  printf '%s/.orch/run/%s.graph.lock\n' "${ORCH_REPO:-.}" "$id"
}

# Write run JSON via cdamux state (adds id/parent/repo). No-op without cdamux.
orch_cdamux_publish_run_json() {
  local json="$1" parent repo
  orch_cdamux_available || return 0
  command -v jq >/dev/null 2>&1 || return 0
  [ -n "${ORCH_RUN_ID:-}" ] || return 0
  [ -n "$json" ] || return 0
  parent="${CDAMUX_AGENT_ID:-}"
  repo="$(cd "${ORCH_REPO:-.}" 2>/dev/null && pwd || printf '%s' "${ORCH_REPO:-.}")"
  json="$(printf '%s' "$json" | jq -c \
    --arg id "$ORCH_RUN_ID" \
    --arg parent "$parent" \
    --arg repo "$repo" \
    '. + {id:$id, run_id:(.run_id // $id), repo:(.repo // $repo)}
     + (if $parent == "" then {parent:null} else {parent:$parent} end)' \
    2>/dev/null)" || return 0
  [ -n "$json" ] || return 0
  orch_cdamux_state_set runs "$ORCH_RUN_ID" "$json"
}

# One Agent per orch worker under $CDAMUX_HOME/agents/ (role=worker).
# Args: worker_id phase [message] [optional agent jq object / phases from progress]
orch_cdamux_publish_worker() {
  local wid="$1" phase="$2" msg="${3:-}" agent_extra="${4:-}"
  local aid host client status parent run json tmux_session log prev cwd=""
  [ -n "$agent_extra" ] || agent_extra='{}'
  orch_cdamux_available || return 0
  command -v jq >/dev/null 2>&1 || return 0
  [ -n "$wid" ] || return 0
  aid="$(orch_cdamux_worker_agent_id "$wid")"
  host=""
  tmux_session=""
  log=""
  if declare -F orch_tmux_on >/dev/null && orch_tmux_on && declare -F orch_tmux_session >/dev/null; then
    host="$(orch_tmux_session "$wid")"
    tmux_session="$host"
    declare -F orch_tmux_log >/dev/null && log="$(orch_tmux_log "$wid")"
  fi
  client="unknown"
  if [ -n "${ORCH_AGENT_CLI:-}" ]; then
    client="$(orch_cdamux_agent_name "$ORCH_AGENT_CLI")"
  fi
  status="$(orch_cdamux_status_from_phase "$phase")"
  # A queued job's worker belongs to its requester (PLAN-549); set but empty = none.
  parent="${ORCH_JOB_REQUESTER-${CDAMUX_AGENT_ID:-}}"
  run="${ORCH_RUN_ID:-}"
  # Worktree path: `cdamux worker clean` only touches worktrees the registry knows (Q13).
  if declare -F orch_worktree_path >/dev/null 2>&1; then
    cwd="$(orch_worktree_path "${ORCH_REPO:-.}" "$wid" "issue-$wid")"
    [ -d "$cwd" ] || cwd=""
  fi
  json="$(jq -cn \
    --arg id "$aid" \
    --arg client "$client" \
    --arg host "$host" \
    --arg status "$status" \
    --arg parent "$parent" \
    --arg run "$run" \
    --arg name "$wid" \
    --arg phase "$phase" \
    --arg message "$msg" \
    --arg tmux_session "$tmux_session" \
    --arg log "$log" \
    --arg cwd "$cwd" \
    --arg updated_at "$(date -u +"%Y-%m-%dT%H:%M:%SZ" 2>/dev/null || date -u)" \
    --argjson extra "$agent_extra" \
    '{id:$id, client:$client, host:(if $host=="" then null else $host end),
      role:"worker", status:$status, name:$name, phase:$phase,
      parent:(if $parent=="" then null else $parent end),
      run:(if $run=="" then null else $run end),
      updated_at:$updated_at}
     + (if $message=="" then {} else {message:$message} end)
     + (if $tmux_session=="" then {} else {tmux_session:$tmux_session, log:$log} end)
     + (if $cwd=="" then {} else {cwd:$cwd} end)
     + ($extra | with_entries(select(.value != null)))')" || return 0
  # `state set` replaces the file: carry over the PR/issue links (orch, detection, override).
  prev="$(orch_cdamux_state_get agents "$aid" || true)"
  if [ -n "$prev" ]; then
    prev="$(jq -c --argjson json "$json" \
      '$json + ({pr, issue, link_override, links_checked_at} | with_entries(select(.value != null)))' \
      <<<"$prev" 2>/dev/null)" && json="$prev"
  fi
  orch_cdamux_state_set agents "$aid" "$json"
  if declare -F orch_log_worker >/dev/null 2>&1; then
    orch_log_worker "$aid" "$client" "$parent" "$host" "$cwd" "$status" "$wid" "$phase"
  fi
  orch_cdamux_parent_msg_worker "$wid" "$phase" "$msg"
}

# Record the PR + source issue on worker $1's Agent (`pr`/`issue`, same shape as
# cdamux-core links). Args: worker_id issue_number pr_json (`gh pr list --json
# number,url,state,title`). Fail-open; the issue URL is derived from the PR URL.
orch_cdamux_publish_links() {
  local wid="$1" issue="$2" pr_json="$3" json
  orch_cdamux_available || return 0
  command -v jq >/dev/null 2>&1 || return 0
  case "$issue" in ''|*[!0-9]*) return 0;; esac
  json="$(jq -c --argjson issue "$issue" --argjson now "$(date +%s)" '
    (.[0] // empty) as $p
    | {pr: {number: $p.number, url: $p.url, state: $p.state, title: $p.title, checked_at: $now},
       issue: {number: $issue, url: ($p.url | sub("/pull/[0-9]+$"; "/issues/\($issue)"))},
       links_checked_at: $now}' <<<"$pr_json" 2>/dev/null)" || return 0
  [ -n "$json" ] || return 0
  cdamux state append agents "$(orch_cdamux_worker_agent_id "$wid")" "$json" >/dev/null 2>&1 8>&- || true
}

# Fail-open `cdamux msg send`. Args: to kind text [from] [ref]
orch_cdamux_msg_send() {
  local to="$1" kind="$2" text="$3" from="${4:-}" ref="${5:-}"
  local args=()
  orch_cdamux_available || return 0
  [ -n "$to" ] && [ -n "$kind" ] && [ -n "$text" ] || return 0
  args=(msg send --to "$to" --kind "$kind")
  [ -n "$from" ] && args+=(--from "$from")
  [ -n "$ref" ] && args+=(--ref "$ref")
  args+=("$text")
  # 8>&-: the repo lock fd must not reach the detached `cdamux msg wake` this may
  # start; it retries for hours and would hold the lock past the run (#550).
  cdamux "${args[@]}" >/dev/null 2>&1 8>&- || true
}

# One parent inbox msg when a worker hits done/blocked/error (ADR-011 §5).
# At-most-once per run via .orch/run/<run_id>.<wid>.parent_msg (retry same issue
# in a new run must notify again). Slice 3: blocked→kind=error (not ask); phase
# stays in text. Marker written after send (failed send may drop that attempt).
# Held frontier items (board-only "waiting on #…") were never dispatched — skip.
# A queued job's lines go to its requester (ORCH_JOB_REQUESTER, decision 1a), never to
# the holder's parent; CDAMUX_AGENT_ID is not overridden, it stamps the run JSON.
orch_cdamux_parent_msg_worker() {
  local wid="$1" phase="$2" msg="${3:-}"
  local parent kind from ref marker wt dir
  parent="${ORCH_JOB_REQUESTER-${CDAMUX_AGENT_ID:-}}"
  [ -n "$parent" ] || return 0
  orch_cdamux_available || return 0
  [ -n "$wid" ] && [ -n "${ORCH_RUN_ID:-}" ] || return 0
  case "$phase" in
    done) kind=done ;;
    blocked|error) kind=error ;;
    *) return 0 ;;
  esac
  # Held = progress blocked for the board, not a worker terminal (ADR-011 §5).
  case "$msg" in
    "waiting on #"*) return 0 ;;
  esac
  dir="${ORCH_REPO:-.}/.orch/run"
  mkdir -p "$dir"
  marker="$dir/${ORCH_RUN_ID}.${wid}.parent_msg"
  [ -f "$marker" ] && return 0
  from="$(orch_cdamux_worker_agent_id "$wid")"
  ref=""
  if declare -F orch_worktree_path >/dev/null 2>&1; then
    wt="$(orch_worktree_path "${ORCH_REPO:-.}" "$wid" "issue-$wid")"
    [ -f "$wt/.orch/worker-result.json" ] && ref="$wt/.orch/worker-result.json"
  fi
  [ -n "$msg" ] || msg="worker #$wid $phase"
  orch_cdamux_msg_send "$parent" "$kind" "worker #$wid $phase: $msg" "$from" "$ref"
  printf '%s\n' "$kind" >"$marker"
}

# Blocked notice (ADR-020 infra verify, silent graph, plan limits): one parent
# kind=error so the orchestrator wakes now, not after the 30 min report wake
# (ADR-020 amendment 2026-12-07). Uses the same marker, so a following progress
# `blocked` does not send a second one. Args: worker_id class
orch_cdamux_parent_report() {
  local wid="$1" class="$2"
  [ -n "$class" ] || return 0
  orch_cdamux_parent_msg_worker "$wid" blocked "$class"
}

# One parent inbox msg at run end with ref to integrator report (ADR-011 §5).
# Args: status [kind=report] [reason]; a reason replaces "finished" in the text.
orch_cdamux_parent_msg_run_end() {
  local status="${1:-ok}" kind="${2:-report}" reason="${3:-}" parent ref marker dir text
  parent="${CDAMUX_AGENT_ID:-}"
  [ -n "$parent" ] || return 0
  orch_cdamux_available || return 0
  [ -n "${ORCH_RUN_ID:-}" ] || return 0
  dir="${ORCH_REPO:-.}/.orch/run"
  mkdir -p "$dir"
  marker="$dir/${ORCH_RUN_ID}.parent_msg_run"
  [ -f "$marker" ] && return 0
  ref="${ORCH_REPO:-.}/.orch/integrator-report.md"
  # Single-issue runs skip the integrator: no report, no ref.
  [ -f "$ref" ] || ref=""
  text="run $ORCH_RUN_ID finished: $status"
  [ -z "$reason" ] || text="run $ORCH_RUN_ID $reason: $status"
  # from=parent: orch harness has no separate run Agent; inbox still gets the line.
  orch_cdamux_msg_send "$parent" "$kind" "$text" "$parent" "$ref"
  printf '%s\n' "$status" >"$marker"
}

# ADR-020 name. Positive seconds (tests use a fraction); anything else is 300.
orch_heartbeat_secs() {
  local s="${ORCH_HEARTBEAT_SECS:-300}"
  case "$s" in
    *[!0-9.]*|*.*.*|.*|*.|'') s=300 ;;
  esac
  awk -v s="$s" 'BEGIN { exit (s+0 > 0) ? 0 : 1 }' || s=300
  printf '%s\n' "$s"
}

# Latest progress phase of this invocation (the file the watchdog rewrites).
# Other *.status files in the run dir are a previous run — leave them out.
orch_heartbeat_phase() {
  local dir id f line phase="running" token newest=-1 mtime waiting=""
  dir="${ORCH_REPO:-.}/.orch/run"
  # shellcheck disable=SC2086
  for id in ${ORCH_HEARTBEAT_IDS:-}; do
    id="${id//[^A-Za-z0-9_-]/}"
    [ -n "$id" ] || continue
    f="$dir/${id}.status"
    [ -f "$f" ] || continue
    mtime="$(stat -c %Y "$f" 2>/dev/null || stat -f %m "$f" 2>/dev/null || echo 0)"
    case "$mtime" in ''|*[!0-9]*) mtime=0 ;; esac
    line="$(cat "$f" 2>/dev/null || true)"
    token="${line%%|*}"
    [ -n "$token" ] || continue
    # A queued heavy step is the phase the parent must see (#637).
    if [ "$token" = "verify-wait" ]; then
      waiting=1
    fi
    if [ "$mtime" -ge "$newest" ]; then
      newest="$mtime"
      phase="$token"
    fi
  done
  if [ -n "$waiting" ]; then
    phase="verify-wait"
  fi
  phase="${phase//[^A-Za-z0-9_-]/}"
  [ -n "$phase" ] || phase="running"
  printf '%s\n' "$phase"
}

# Issue ids captured when the run loop armed the timer (command order).
orch_heartbeat_issues() {
  local ids="${ORCH_HEARTBEAT_IDS:-}" out="" id
  # shellcheck disable=SC2086
  for id in $ids; do
    id="${id//[^A-Za-z0-9_-]/}"
    [ -n "$id" ] || continue
    out="${out:+$out,}$id"
  done
  [ -n "$out" ] || out="-"
  # shortcut: cut at 180 chars, raise if one run lists hundreds of issues
  if [ "${#out}" -gt 180 ]; then
    out="${out:0:180}"
  fi
  printf '%s\n' "$out"
}

# phase, age (seconds since the timer was armed), issue ids. One short line.
orch_heartbeat_text() {
  local now started age phase ids
  now="$(date +%s)"
  started="${ORCH_HEARTBEAT_STARTED:-$now}"
  case "$started" in ''|*[!0-9]*) started="$now" ;; esac
  age=$((now - started))
  [ "$age" -ge 0 ] || age=0
  phase="$(orch_heartbeat_phase)"
  ids="$(orch_heartbeat_issues)"
  printf 'heartbeat phase=%s age=%ss issues=%s\n' "$phase" "$age" "$ids"
}

# One parent kind=report. No parent id → no send. Not the terminal-message marker.
orch_heartbeat_tick() {
  local parent="${CDAMUX_AGENT_ID:-}"
  [ -n "$parent" ] || return 0
  orch_cdamux_available || return 0
  orch_cdamux_msg_send "$parent" report "$(orch_heartbeat_text)" "$parent"
}

# First tick waits one full interval, then one report per interval until stopped.
orch_heartbeat_loop() {
  local secs stop
  secs="$(orch_heartbeat_secs)"
  stop="${ORCH_REPO:-.}/.orch/run/.heartbeat-stop"
  while [ ! -f "$stop" ]; do
    sleep "$secs" || return 0
    [ -f "$stop" ] && return 0
    orch_heartbeat_tick || true
  done
}

# Arm the print-mode timer. Args: issue ids of this invocation (space-separated).
# A fresh bash so the loop does not inherit orch.sh's EXIT/TERM trap.
# No parent, or no cdamux → no process.
orch_heartbeat_start() {
  local ids="${1:-}" dir
  [ -n "${CDAMUX_AGENT_ID:-}" ] || return 0
  orch_cdamux_available || return 0
  [ -z "${ORCH_HEARTBEAT_PID:-}" ] || return 0
  dir="${ORCH_REPO:-.}/.orch/run"
  mkdir -p "$dir"
  rm -f "$dir/.heartbeat-stop"
  export ORCH_HEARTBEAT_SECS="${ORCH_HEARTBEAT_SECS:-300}"
  export ORCH_HEARTBEAT_STARTED="$(date +%s)"
  export ORCH_HEARTBEAT_IDS="$ids"
  export ORCH_REPO="${ORCH_REPO:-.}"
  export -f orch_heartbeat_loop orch_heartbeat_secs orch_heartbeat_tick \
    orch_heartbeat_text orch_heartbeat_phase orch_heartbeat_issues \
    orch_cdamux_available orch_cdamux_msg_send
  # 8>&-: a SIGKILLed run skips its exit trap; the loop must not keep the repo lock.
  bash -c 'orch_heartbeat_loop' 8>&- &
  ORCH_HEARTBEAT_PID=$!
}

# Stop before run-end so a short run does not emit a heartbeat on the way out.
orch_heartbeat_stop() {
  local pid="${ORCH_HEARTBEAT_PID:-}" dir
  [ -n "$pid" ] || return 0
  dir="${ORCH_REPO:-.}/.orch/run"
  mkdir -p "$dir"
  : >"$dir/.heartbeat-stop"
  if declare -F orch_kill_tree >/dev/null 2>&1; then
    orch_kill_tree "$pid"
  else
    kill "$pid" 2>/dev/null || true
  fi
  wait "$pid" 2>/dev/null || true
  unset ORCH_HEARTBEAT_PID
}
