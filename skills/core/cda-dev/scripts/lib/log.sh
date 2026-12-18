#!/usr/bin/env bash
# shellcheck shell=bash
# Event log v2 writer (ADR-027): every orch fact enters `cdamux log append`, the one
# append path. Fail-open: no cdamux, an old cdamux without `log`, a busy lock → no-op.

# Idem keys this process already appended (see orch_log_worker).
_ORCH_LOG_SEEN=""

# orch_log_append TYPE [DATA_JSON] [IDEM] [TASK] [AGENT]
# Scope keys come from the run: ORCH_RUN_ID → --run, ORCH_REPO → --repo. AGENT is the
# actor (default: $CDAMUX_AGENT_ID, the orchestrator the run belongs to).
orch_log_append() {
  local type="$1" data="${2:-}" idem="${3:-}" task="${4:-}" agent="${5:-}"
  local args=(log append --type "$type" --client orch.sh)
  command -v cdamux >/dev/null 2>&1 || return 0
  [ -n "$data" ] || data='{}'
  args+=(--data "$data")
  [ -z "$idem" ] || args+=(--idem "$idem")
  [ -z "$task" ] || args+=(--task "$task")
  [ -z "$agent" ] || args+=(--agent "$agent")
  [ -z "${ORCH_RUN_ID:-}" ] || args+=(--run "$ORCH_RUN_ID")
  [ -z "${ORCH_REPO:-}" ] || args+=(--repo "$ORCH_REPO")
  # 8>&-: the repo lock fd must not reach the child (same rule as orch_cdamux_msg_send).
  cdamux "${args[@]}" >/dev/null 2>&1 8>&- || true
}

# run.start — once per run id (a retried publish returns the first seq).
orch_log_run_start() {
  command -v jq >/dev/null 2>&1 || return 0
  orch_log_append run.start \
    "$(jq -cn --arg mode "${MODE:-}" --arg parent "${CDAMUX_AGENT_ID:-}" \
      '{mode:$mode} + (if $parent == "" then {} else {parent:$parent} end)')" \
    "run.start:${ORCH_RUN_ID:-}"
}

# run.end — STATUS is the run status (ok|blocked), REASON optional.
orch_log_run_end() {
  command -v jq >/dev/null 2>&1 || return 0
  orch_log_append run.end \
    "$(jq -cn --arg status "${1:-ok}" --arg reason "${2:-}" \
      '{status:$status} + (if $reason == "" then {} else {reason:$reason} end)')" \
    "run.end:${ORCH_RUN_ID:-}"
}

# agent.spawn (once per agent) and agent.status (once per phase and run) of a worker.
# Args: agent_id client parent host cwd status name phase
orch_log_worker() {
  command -v jq >/dev/null 2>&1 || return 0
  command -v cdamux >/dev/null 2>&1 || return 0
  local aid="$1" client="$2" parent="$3" host="$4" cwd="$5" status="$6" name="$7" phase="$8"
  local skey="agent.status:$aid:${ORCH_RUN_ID:-}:$phase" spawn_json="" status_json=""
  # Publishing runs on every progress tick, inside the agent watchdog window: skip a
  # key this process already wrote (the idem key makes a repeat a no-op anyway).
  case "$_ORCH_LOG_SEEN" in *"|$skey|"*) return 0 ;; esac
  _ORCH_LOG_SEEN="${_ORCH_LOG_SEEN}|$skey|"
  if [[ "$_ORCH_LOG_SEEN" != *"|agent.spawn:$aid|"* ]]; then
    _ORCH_LOG_SEEN="${_ORCH_LOG_SEEN}|agent.spawn:$aid|"
    spawn_json="$(jq -cn --arg agent "$aid" --arg client "$client" --arg parent "$parent" \
      --arg host "$host" --arg cwd "$cwd" --arg name "$name" \
      '{agent:$agent, client:$client, role:"worker", name:$name}
       + (if $parent == "" then {} else {parent:$parent} end)
       + (if $host == "" then {} else {host:$host} end)
       + (if $cwd == "" then {} else {cwd:$cwd} end)')"
    orch_log_append agent.spawn "$spawn_json" "agent.spawn:$aid" "" "$aid"
  fi
  status_json="{\"status\":\"$status\",\"phase\":\"$phase\",\"source\":\"orch\"}"
  case "$status$phase" in *[\"\\]*) status_json="$(jq -cn --arg status "$status" --arg phase "$phase" '{status:$status, phase:$phase, source:"orch"}')" ;; esac
  orch_log_append agent.status "$status_json" "$skey" "" "$aid"
}
