#!/usr/bin/env bash
# Publish path: orch graph/progress → cdamux state under temp CDAMUX_HOME (#252 hard cut).
set -euo pipefail
TROOT="$(cd "$(dirname "$0")" && pwd)"
source "$TROOT/helpers.sh"
source "$TROOT/../lib/graph.sh"
source "$TROOT/../lib/progress.sh"

if ! command -v jq >/dev/null 2>&1; then
  echo "skip: jq not installed"
  exit 0
fi

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
HOME_DIR="$TMP/cdamux-home"
REPO="$TMP/repo"
mkdir -p "$HOME_DIR" "$REPO"
export ORCH_REPO="$REPO" ORCH_PROGRESS=0 CDAMUX_HOME="$HOME_DIR" ORCH_TMUX=0
unset ORCH_RUN_ID CDAMUX_AGENT_ID
orch_test_stub_cdamux "$TMP"

# --- (1) publish with cdamux: run + nodes + worker Agent ---
orch_graph_init "run-pub-1"
orch_graph_upsert_node "worker-42" worker agent running "hello" ""
ORCH_PROGRESS=0 orch_progress_set 42 agent "iter 1" 2>/dev/null

assert_file "$HOME_DIR/runs/run-pub-1.json" "run published under CDAMUX_HOME"
assert_eq "$(jq -r .id "$HOME_DIR/runs/run-pub-1.json")" "run-pub-1" "run id field"
assert_eq "$(jq -r .parent "$HOME_DIR/runs/run-pub-1.json")" "null" "no parent without CDAMUX_AGENT_ID"
assert_eq "$(jq -r '.nodes[] | select(.id=="worker-42") | .status' "$HOME_DIR/runs/run-pub-1.json")" \
  "running" "nodes mirrored into run"
assert_eq "$(test -e "$REPO/.orch/graph/live/run-pub-1.json" && echo yes || echo no)" "no" \
  "no repo graph writer"
assert_eq "$(test -e "$REPO/.orch/run/status.json" && echo yes || echo no)" "no" \
  "no status.json aggregate"

aid="$(cat "$REPO/.orch/run/42.agent_id")"
assert_file "$HOME_DIR/agents/${aid}.json" "worker Agent published"
assert_eq "$(jq -r .role "$HOME_DIR/agents/${aid}.json")" "worker" "agent role"
assert_eq "$(jq -r '.cwd // "none"' "$HOME_DIR/agents/${aid}.json")" "none" "no cwd before the worktree exists"
source "$TROOT/../lib/worktree.sh"
mkdir -p "$(orch_worktree_path "$REPO" 42 issue-42)"
ORCH_PROGRESS=0 orch_progress_set 42 agent "iter 2" 2>/dev/null
assert_eq "$(jq -r .cwd "$HOME_DIR/agents/${aid}.json")" "$(orch_worktree_path "$REPO" 42 issue-42)" \
  "worker Agent records its worktree as cwd (clean registry)"
assert_eq "$(jq -r .run "$HOME_DIR/agents/${aid}.json")" "run-pub-1" "agent linked to run"
assert_eq "$(jq -r .parent "$HOME_DIR/agents/${aid}.json")" "null" "worker parent null without orch"
assert_eq "$(jq -r .status "$HOME_DIR/agents/${aid}.json")" "working" "phase agent → working"
assert_eq "$(jq -r .phase "$HOME_DIR/agents/${aid}.json")" "agent" "phase field on agent"

# --- event log v2 (ADR-027): the same facts also go through `cdamux log append` ---
log_calls="$(cat "$HOME_DIR/log/stub-append.log")"
assert_contains "$log_calls" "--type run.start" "run.start journaled"
assert_contains "$log_calls" "--idem run.start:run-pub-1 " "run.start idempotent per run"
assert_contains "$log_calls" "--type agent.spawn" "agent.spawn journaled"
assert_contains "$log_calls" "--idem agent.spawn:${aid} " "agent.spawn idempotent per agent"
assert_contains "$log_calls" "--type agent.status" "agent.status journaled"
assert_contains "$log_calls" "--client orch.sh" "writer is orch.sh"
assert_contains "$log_calls" "--run run-pub-1" "events carry the run id"

# --- (2) sub-run: CDAMUX_AGENT_ID becomes run.parent ---
export CDAMUX_AGENT_ID="a-parent1"
orch_graph_init "run-sub-1"
orch_graph_upsert_node "w1" worker pending queued "q" ""
ORCH_PROGRESS=0 orch_progress_set 7 pending "queued" 2>/dev/null
assert_eq "$(jq -r .parent "$HOME_DIR/runs/run-sub-1.json")" "a-parent1" "run is sub-run of CDAMUX_AGENT_ID"
aid7="$(cat "$REPO/.orch/run/7.agent_id")"
assert_eq "$(jq -r .parent "$HOME_DIR/agents/${aid7}.json")" "a-parent1" "worker parent is orchestrator"
assert_eq "$(jq -r .status "$HOME_DIR/agents/${aid7}.json")" "idle" "phase pending → idle"
unset CDAMUX_AGENT_ID

# --- failure is `error`, a wait stays `blocked` (ADR-011 §3) ---
ORCH_PROGRESS=0 orch_progress_set 7 error "worker loop failed" 2>/dev/null
assert_eq "$(jq -r .status "$HOME_DIR/agents/${aid7}.json")" "error" "phase error → error"
ORCH_PROGRESS=0 orch_progress_set 7 blocked "waiting on #15" 2>/dev/null
assert_eq "$(jq -r .status "$HOME_DIR/agents/${aid7}.json")" "blocked" "phase blocked → blocked"

# --- PR/issue links: recorded once, kept by later progress publishes (state set replaces) ---
orch_cdamux_publish_links 7 7 '[{"number":12,"url":"https://github.com/o/r/pull/12","state":"OPEN","title":"feat: x"}]'
assert_eq "$(jq -r .pr.number "$HOME_DIR/agents/${aid7}.json")" "12" "orch records the PR"
assert_eq "$(jq -r .pr.url "$HOME_DIR/agents/${aid7}.json")" "https://github.com/o/r/pull/12" "orch records the PR url"
assert_eq "$(jq -r .issue.url "$HOME_DIR/agents/${aid7}.json")" "https://github.com/o/r/issues/7" "issue url derived from the PR"
ORCH_PROGRESS=0 orch_progress_set 7 done "PR #12 green" 2>/dev/null
assert_eq "$(jq -r .status "$HOME_DIR/agents/${aid7}.json")" "done" "progress publish still updates the agent"
assert_eq "$(jq -r .pr.number "$HOME_DIR/agents/${aid7}.json")" "12" "progress publish keeps the PR link"
assert_eq "$(jq -r .issue.number "$HOME_DIR/agents/${aid7}.json")" "7" "progress publish keeps the issue link"
orch_cdamux_publish_links 7 7 'not json'
assert_eq "$(jq -r .pr.number "$HOME_DIR/agents/${aid7}.json")" "12" "bad gh output leaves links untouched"

# --- mint skips ids already under agents/: first draw aaaaa, then bbbbb ---
tr() {
  [ "${1:-}" = -dc ] || { command tr "$@"; return; }
  if [ -e "$TMP/drawn" ]; then echo bbbbb; else : >"$TMP/drawn"; echo aaaaa; fi
}
: >"$HOME_DIR/agents/a-aaaaa.json"
assert_eq "$(orch_cdamux_mint_agent_id)" "a-bbbbb" "mint retries a taken id"
: >"$HOME_DIR/agents/a-bbbbb.json"
rc=0; orch_cdamux_mint_agent_id >/dev/null || rc=$?
assert_eq "$rc" "1" "mint gives up when every draw is taken"
rm -f "$TMP/drawn" "$HOME_DIR/agents/a-aaaaa.json" "$HOME_DIR/agents/a-bbbbb.json"
unset -f tr

# --- (3) graph-node.sh surface still works and publishes ---
GN="$TROOT/../../../cda-graph/scripts/graph-node.sh"
unset ORCH_RUN_ID
gf="$(bash "$GN" init --repo "$REPO" --run-id "gn-1")"
assert_file "$gf" "graph-node init writes CDAMUX_HOME run"
assert_file "$HOME_DIR/runs/gn-1.json" "graph-node init publishes run"
bash "$GN" node --repo "$REPO" --run-id gn-1 --id n1 --kind worker --phase p --status running
assert_eq "$(jq -r '.nodes[0].id' "$HOME_DIR/runs/gn-1.json")" "n1" "graph-node node publishes"
bash "$GN" finish --repo "$REPO" --run-id gn-1 --outcome ok
assert_eq "$(jq -r .status "$HOME_DIR/runs/gn-1.json")" "ok" "graph-node finish publishes status"
assert_contains "$(cat "$HOME_DIR/log/stub-append.log")" "--idem run.end:gn-1" "graph-node finish journals run.end"

# --- (4) parallel upsert: published run must keep all nodes (flock on RMW) ---
if command -v flock >/dev/null 2>&1; then
  export -f orch_graph_enabled orch_graph_writable orch_graph_file orch_graph_now orch_graph_init orch_graph_session
  export -f orch_graph_point_current orch_graph_archive orch_graph_archive_stale
  export -f orch_graph_locked_jq orch_graph_upsert_node orch_graph_add_edge orch_graph_finish
  export -f orch_cdamux_available orch_cdamux_state_set orch_cdamux_state_get orch_cdamux_home
  export -f orch_cdamux_publish_run orch_cdamux_publish_run_json orch_cdamux_publish_worker
  export -f orch_cdamux_mint_agent_id orch_cdamux_worker_agent_id orch_cdamux_status_from_phase
  export -f orch_cdamux_run_path orch_cdamux_run_lock orch_cdamux_agent_name
  export -f orch_cdamux_msg_send orch_cdamux_parent_msg_worker orch_cdamux_parent_msg_run_end
  unset ORCH_RUN_ID
  orch_graph_init "run-race-1"
  export CDAMUX_STUB_SLEEP_RUNS=invert
  for i in 1 2 3 4 5 6 7 8; do
    (
      orch_graph_upsert_node "w-race-$i" worker agent running "r$i" ""
    ) &
  done
  wait
  unset CDAMUX_STUB_SLEEP_RUNS
  pub_ids="$(jq -r '[.nodes[].id] | sort | join(",")' "$HOME_DIR/runs/run-race-1.json")"
  assert_eq "$(jq '.nodes | length' "$HOME_DIR/runs/run-race-1.json")" "8" "all 8 race nodes published"
  assert_contains "$pub_ids" "w-race-1" "race node 1 present"
else
  echo "SKIP parallel publish race (flock not installed)"
fi

# --- (5) no-op without cdamux on PATH: pipeline continues, no CDAMUX_HOME writes ---
mkdir -p "$TMP/nocdamux"
PATH="$(orch_test_path_without "$TMP/nocdamux" cdamux)"
export PATH
! command -v cdamux >/dev/null 2>&1
orch_cdamux_available && assert_eq yes no "cdamux must be absent" || assert_eq ok ok "cdamux absent"
rm -rf "$HOME_DIR/runs" "$HOME_DIR/agents"
mkdir -p "$HOME_DIR"
orch_graph_init "run-noop"
orch_graph_upsert_node "x" worker agent running "y" ""
ORCH_PROGRESS=0 orch_progress_set 99 agent "no cdamux" 2>/dev/null
assert_file "$REPO/.orch/run/99.json" "worker artefact still written without cdamux"
assert_eq "$(test -e "$REPO/.orch/graph/live/run-noop.json" && echo yes || echo no)" "no" \
  "no graph without cdamux"
if [ -e "$HOME_DIR/runs/run-noop.json" ]; then
  assert_eq present absent "no CDAMUX_HOME run without cdamux"
else
  assert_eq ok ok "no CDAMUX_HOME run without cdamux"
fi

summary
