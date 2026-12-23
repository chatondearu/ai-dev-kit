#!/usr/bin/env bash
# graph-plan: max_parallel cap is honored; files outside a task's `paths` block it.
set -euo pipefail
TROOT="$(cd "$(dirname "$0")" && pwd)"
source "$TROOT/helpers.sh"

if ! command -v jq >/dev/null 2>&1; then
  echo "skip: jq not installed"
  exit 0
fi

source "$TROOT/../lib/worktree.sh"
source "$TROOT/../lib/progress.sh"
source "$TROOT/../lib/sandbox.sh"
source "$TROOT/../lib/loop.sh"
source "$TROOT/../lib/graph.sh"

TMP="$(mktemp -d)"
trap 'git -C "$TMP" worktree prune 2>/dev/null || true; rm -rf "$TMP"' EXIT

git -C "$TMP" init -q
git -C "$TMP" config user.email t@test
git -C "$TMP" config user.name t
echo init >"$TMP/README"
git -C "$TMP" add README
git -C "$TMP" commit -qm init

export ORCH_REPO="$TMP" ORCH_PROMPTS_DIR=/nonexistent ORCH_PROGRESS=0 ORCH_TMUX=0
export CDAMUX_HOME="$TMP/cdamux"
mkdir -p "$CDAMUX_HOME"
orch_test_stub_cdamux "$TMP"
export STUB_LOG="$TMP/worker.log" STUB_TIERS="$TMP/tiers.log"

# Stub worker: log start/end markers, optionally write STUB_WRITE (relative to the worktree).
# STUB_BARRIER=N: hold until N workers have started, so overlap does not depend on host
# load. The wait is bounded (~30 s): if tasks run serially, `end` gets logged and the
# overlap assert fails instead of hanging. Without it, the sleep widens the window in
# which a broken cap would be seen.
orch_graph_worker() {
  local wt="$1" i
  echo "start $ORCH_WORKER_ID" >>"$STUB_LOG"
  echo "$ORCH_WORKER_ID ${ORCH_TIER:-none}" >>"$STUB_TIERS"
  if [ -n "${STUB_BARRIER:-}" ]; then
    for ((i = 0; i < 600; i++)); do
      [ "$(grep -c '^start' "$STUB_LOG")" -ge "$STUB_BARRIER" ] && break
      sleep 0.05
    done
  else
    sleep 0.3
  fi
  if [ -n "${STUB_WRITE:-}" ]; then
    mkdir -p "$wt/$(dirname "$STUB_WRITE")"
    echo x >"$wt/$STUB_WRITE"
  fi
  echo "end $ORCH_WORKER_ID" >>"$STUB_LOG"
}
export -f orch_graph_worker

node_msg() { jq -r --arg id "$1" '.nodes[] | select(.id == $id) | "\(.status) \(.message)"' "$(orch_graph_file)"; }

# (a) three tasks, cap 1 → start/end markers never interleave.
PLAN3="$TMP/plan3.json"
cat >"$PLAN3" <<'EOF'
{"issue":11,"tasks":[
  {"id":"a","paths":["src/a/"],"prompt":"a"},
  {"id":"b","paths":["src/b/"],"prompt":"b"},
  {"id":"c","paths":["src/c/"],"prompt":"c"}]}
EOF
: >"$STUB_LOG"
ORCH_MAX_PARALLEL=1 orch_graph_plan_run "$PLAN3" 11 2>/dev/null
assert_eq "$(grep -c '^end' "$STUB_LOG")" "3" "cap 1: all three tasks ran"
assert_eq "$(awk '{print $1}' "$STUB_LOG" | paste -sd' ' -)" "start end start end start end" "cap 1: no overlap"

# Control: cap 3 does overlap (proves the check above can fail).
sed 's/"issue":11/"issue":12/' "$PLAN3" >"$TMP/plan3b.json"
: >"$STUB_LOG"
STUB_BARRIER=3 ORCH_MAX_PARALLEL=3 orch_graph_plan_run "$TMP/plan3b.json" 12 2>/dev/null
assert_eq "$(head -n3 "$STUB_LOG" | awk '{print $1}' | paste -sd' ' -)" "start start start" "cap 3: tasks overlap"

# (b) file outside paths → blocked, file named in the reason.
PLAN1="$TMP/plan1.json"
echo '{"issue":13,"tasks":[{"id":"a","paths":["src/a/"],"prompt":"a"}]}' >"$PLAN1"
: >"$STUB_LOG"
rc=0
STUB_WRITE="src/other/leak.txt" orch_graph_plan_run "$PLAN1" 13 2>/dev/null || rc=$?
assert_eq "$rc" "1" "outside paths: plan fails"
assert_contains "$(node_msg task-a)" "blocked paths: src/other/leak.txt" "outside paths: node blocked with file"

# (c) file inside paths → done.
echo '{"issue":14,"tasks":[{"id":"a","paths":["src/a/"],"prompt":"a"}]}' >"$PLAN1"
rc=0
STUB_WRITE="src/a/ok.txt" orch_graph_plan_run "$PLAN1" 14 2>/dev/null || rc=$?
assert_eq "$rc" "0" "inside paths: plan ok"
assert_eq "$(node_msg task-a)" "done complete" "inside paths: node done"

# (d) task `tier` becomes the worker's start tier; a task without one sets none.
echo '{"issue":15,"tasks":[{"id":"a","paths":["src/a/"],"prompt":"a","tier":"large"},{"id":"b","paths":["src/b/"],"prompt":"b"}]}' >"$PLAN1"
: >"$STUB_TIERS"
ORCH_GRAPH_PLAN_PARALLEL=0 orch_graph_plan_run "$PLAN1" 15 2>/dev/null
assert_eq "$(paste -sd, "$STUB_TIERS")" "task-a large,task-b none" "task tier is the worker start tier"

# (e) the issue worktree is cut from ORCH_BASE (origin/<default> in orch.sh), not the
# possibly stale local HEAD (Q11, H6).
git -C "$TMP" branch -q upstream
git -C "$TMP" checkout -q upstream
echo up >"$TMP/up.txt"
git -C "$TMP" add up.txt
git -C "$TMP" commit -qm upstream
git -C "$TMP" checkout -q -
echo '{"issue":16,"tasks":[{"id":"a","paths":["src/a/"],"prompt":"a"}]}' >"$PLAN1"
ORCH_BASE=upstream orch_graph_plan_run "$PLAN1" 16 2>/dev/null || true
assert_file "$(orch_worktree_path "$TMP" 16 issue-16)/up.txt" "graph-plan worktree starts from ORCH_BASE"

# (f) a silent task (rc 6) keeps the watchdog reason. It is not "agent failed".
# The issue copy is one parent kind=error. Progress must not add a second line.
orch_graph_worker() {
  mkdir -p "${ORCH_REPO}/.orch/run"
  printf '%s\n' "blocked|silent graph implement 1/1 (0.2s)" >"${ORCH_REPO}/.orch/run/${ORCH_WORKER_ID}.status"
  return 6
}
export -f orch_graph_worker
echo '{"issue":17,"tasks":[{"id":"a","paths":["src/a/"],"prompt":"a"}]}' >"$PLAN1"
rc=0
export CDAMUX_AGENT_ID="a-parent463" ORCH_RUN_ID="run-keep"
inbox="$CDAMUX_HOME/inbox/a-parent463.jsonl"
rm -f "$inbox"
orch_graph_plan_run "$PLAN1" 17 2>/dev/null || rc=$?
assert_eq "$rc" "1" "silent task still fails the plan"
assert_eq "$(node_msg task-a)" "blocked silent graph implement 1/1 (0.2s)" \
  "rc 6 keeps the blocked reason on the task node"
assert_eq "$(cat "$TMP/.orch/run/17.status")" "blocked|silent graph implement 1/1 (0.2s)" \
  "rc 6 is not relabelled graph-plan task failed"
assert_file "$inbox" "issue parent report recorded"
assert_eq "$(wc -l <"$inbox" | tr -d ' ')" "1" "issue copy is one parent line"
assert_eq "$(jq -r .kind "$inbox")" "error" "issue inbox line is kind=error"
assert_contains "$(jq -r .text "$inbox")" "silent graph implement 1/1 (0.2s)" \
  "issue report keeps the watchdog reason"
assert_eq "$(cat "$TMP/.orch/run/run-keep.17.parent_msg")" "error" "marker records error"

summary
