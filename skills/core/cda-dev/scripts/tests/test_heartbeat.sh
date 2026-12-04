#!/usr/bin/env bash
# Print-mode parent heartbeat (ADR-020 / #464).
# The run loop arms one timer; a fake cdamux records kind=report lines.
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
cleanup() {
  orch_heartbeat_stop || true
  rm -rf "$TMP"
}
trap cleanup EXIT
HOME_DIR="$TMP/cdamux-home"
REPO="$TMP/repo"
mkdir -p "$HOME_DIR" "$REPO"
export ORCH_REPO="$REPO" ORCH_PROGRESS=0 CDAMUX_HOME="$HOME_DIR" ORCH_TMUX=0
unset ORCH_RUN_ID CDAMUX_AGENT_ID ORCH_HEARTBEAT_SECS ORCH_HEARTBEAT_IDS ORCH_HEARTBEAT_STARTED
orch_test_stub_cdamux "$TMP"

inbox="$HOME_DIR/inbox/a-parent464.jsonl"

hb_texts() {
  [ -f "$inbox" ] || return 0
  jq -r 'select(.text | startswith("heartbeat ")) | .text' "$inbox"
}

hb_count() {
  hb_texts | wc -l | tr -d ' '
}

wait_hb() {
  local n="$1" i=0
  while [ "$(hb_count)" -lt "$n" ]; do
    i=$((i + 1))
    if [ "$i" -gt 200 ]; then
      printf 'FAIL timed out waiting for %s heartbeats (have %s)\n' "$n" "$(hb_count)" >&2
      return 1
    fi
    sleep 0.05
  done
}

age_of() {
  printf '%s\n' "$1" | sed -n 's/.*age=\([0-9][0-9]*\)s.*/\1/p'
}

# --- default interval name ---
unset ORCH_HEARTBEAT_SECS
assert_eq "$(orch_heartbeat_secs)" "300" "ORCH_HEARTBEAT_SECS defaults to 300"
assert_eq "$(ORCH_HEARTBEAT_SECS=0.4 orch_heartbeat_secs)" "0.4" "tests can shorten the interval"
assert_eq "$(ORCH_HEARTBEAT_SECS=0 orch_heartbeat_secs)" "300" "zero falls back to 300"
assert_eq "$(ORCH_HEARTBEAT_SECS=foo orch_heartbeat_secs)" "300" "garbage falls back to 300"

# --- tick text: phase, age, issue ids (blocked stays a phase, not a new kind) ---
mkdir -p "$REPO/.orch/run"
printf 'blocked|silent graph fix 1/3\n' >"$REPO/.orch/run/464.status"
export ORCH_HEARTBEAT_IDS="464 465" ORCH_HEARTBEAT_STARTED="$(date +%s)"
text="$(orch_heartbeat_text)"
assert_contains "$text" "phase=blocked" "text names the watchdog phase"
assert_contains "$text" "age=" "text names age"
assert_contains "$text" "issues=464,465" "text names the invocation issue ids"
assert_eq "$(printf '%s' "$text" | awk 'length>240 { print "long" }')" "" "heartbeat line stays short"
printf 'error|stale other run\n' >"$REPO/.orch/run/999.status"
assert_eq "$(orch_heartbeat_phase)" "blocked" "stray status files are not the current phase"

# --- parent set: ticks follow the phase and stay one interval apart ---
export CDAMUX_AGENT_ID="a-parent464" ORCH_HEARTBEAT_SECS=1 ORCH_RUN_ID="run-hb"
rm -f "$REPO/.orch/run"/*.status
ORCH_PROGRESS=0 orch_progress_set 464 agent "starting" 2>/dev/null
orch_heartbeat_start "464 465"
wait_hb 1
first="$(hb_texts | head -n1)"
assert_contains "$first" "phase=agent" "first tick has the current phase"
assert_contains "$first" "issues=464,465" "first tick has the issue ids"
assert_eq "$(jq -r 'select(.text | startswith("heartbeat ")) | .kind' "$inbox" | head -n1)" "report" \
  "heartbeat is kind=report"
ORCH_PROGRESS=0 orch_progress_set 464 verify "bash scripts/verify.sh" 2>/dev/null
wait_hb 2
second="$(hb_texts | sed -n '2p')"
assert_contains "$second" "phase=verify" "next tick shows the new phase"
assert_contains "$second" "issues=464,465" "next tick keeps the issue ids"
age1="$(age_of "$first")"
age2="$(age_of "$second")"
if [ "$age2" -ge $((age1 + 1)) ]; then
  PASSES=$((PASSES + 1))
else
  FAILS=$((FAILS + 1))
  printf 'FAIL ticks are one interval apart\n  age1=%s age2=%s\n' "$age1" "$age2" >&2
fi
# blocked is still a report, not the terminal kind=error mapping
printf 'blocked|silent\n' >"$REPO/.orch/run/464.status"
orch_heartbeat_tick
last="$(tail -n1 "$inbox")"
assert_eq "$(printf '%s' "$last" | jq -r .kind)" "report" "blocked phase heartbeat stays kind=report"
assert_contains "$(printf '%s' "$last" | jq -r .text)" "phase=blocked" "tick reads the blocked phase"
orch_heartbeat_stop
held="$(hb_count)"
sleep 1.2
assert_eq "$(hb_count)" "$held" "stop ends the timer"

# --- no parent id: the tick sends nothing ---
unset CDAMUX_AGENT_ID
rm -f "$inbox"
orch_heartbeat_tick
orch_heartbeat_start "464"
assert_eq "${ORCH_HEARTBEAT_PID:-}" "" "no timer without a parent id"
sleep 0.3
assert_eq "$(test -e "$inbox" && echo yes || echo no)" "no" "no inbox without a parent id"

# --- run ends inside the first interval: run-end only, plus the terminal line ---
export CDAMUX_AGENT_ID="a-parent464" ORCH_HEARTBEAT_SECS=5
orch_graph_init "run-short"
ORCH_PROGRESS=0 orch_progress_set 7 done "PR #1 green" 2>/dev/null
orch_heartbeat_start "7"
orch_graph_finish ok
assert_eq "$(jq -r 'select(.text | startswith("heartbeat ")) | .text' "$inbox" | wc -l | tr -d ' ')" "0" \
  "no heartbeat before the first interval"
assert_eq "$(jq -r 'select(.kind == "done") | .kind' "$inbox" | wc -l | tr -d ' ')" "1" \
  "terminal message still sent once"
assert_eq "$(jq -r 'select(.text | startswith("run ")) | .text' "$inbox")" \
  "run run-short finished: ok" "run-end message still sent"
assert_eq "${ORCH_HEARTBEAT_PID:-}" "" "run-end stops the timer"

summary
