#!/usr/bin/env bash
# ADR-020: a silent graph implement / graph fix blocks once and skips the next hop.
set -euo pipefail
TROOT="$(cd "$(dirname "$0")" && pwd)"
source "$TROOT/helpers.sh"
source "$TROOT/../lib/agents.sh"
source "$TROOT/../lib/verify.sh"
source "$TROOT/../lib/loop.sh"
source "$TROOT/../lib/graph.sh"
source "$TROOT/../lib/progress.sh"
export ORCH_GRAPH=0 ORCH_GRAPH_VERIFY=0 ORCH_PROGRESS=0 ORCH_TMUX=0

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

unset ORCH_SILENT_GRAPH_SECS
assert_eq "$(orch_silent_graph_secs)" "900" "default silence bound is 900"

# Regression: BSD date prints a literal N for %N and the clock fell back to whole
# seconds. A whole-second clock always ends in 000.
sub_second=no
for _ in 1 2 3 4 5; do
  ms="$(orch_epoch_ms)"
  case "$ms" in *[!0-9]*|'') ms=0 ;; esac
  [ $((ms % 1000)) -ne 0 ] && sub_second=yes
  sleep 0.013
done
assert_eq "$sub_second" "yes" "orch_epoch_ms has sub-second precision"

FAKE="$TMP/fake"
mkdir -p "$FAKE"
# Virtual clock for every watchdog test: time moves only when an agent advances
# it, so host load can neither fake silence nor hide it. Agents that must keep
# the watchdog quiet advance only after it has sampled their growth (`seen` waits
# for two clock reads); silent agents advance past the bound at once.
export ORCH_TEST_CLOCK="$TMP/clock"
printf '0\n' >"$ORCH_TEST_CLOCK"
: >"$ORCH_TEST_CLOCK.reads"
cat >"$FAKE/vclock" <<'EOF'
#!/usr/bin/env bash
c="$ORCH_TEST_CLOCK"
reads() { wc -c <"$c.reads" | tr -d ' '; }
case "${1:-now}" in
  now) cat "$c"; printf x >>"$c.reads" ;;
  advance) n="$(cat "$c")"; printf '%s\n' $((n + $2)) >"$c.tmp"; mv "$c.tmp" "$c" ;;
  seen)
    r0="$(reads)"
    i=0
    while [ "$(reads)" -lt $((r0 + 2)) ] && [ "$i" -lt 1000 ]; do
      sleep 0.02
      i=$((i + 1))
    done
    ;;
esac
EOF
chmod +x "$FAKE/vclock"
export ORCH_EPOCH_MS_CMD="$FAKE/vclock"
PROMPT="$TMP/prompt.md"
printf 'fix\n' >"$PROMPT"
orch_test_stub_cdamux "$TMP"

# Pane bytes count without a live server: fake tmux reports history + the visible pane.
PANE="$TMP/pane.txt"
HIST="$TMP/hist.txt"
printf 'abc' >"$PANE"
printf '10\n' >"$HIST"
cat >"$FAKE/tmux" <<EOF
#!/bin/sh
case "\$1" in
  has-session) exit 0 ;;
  display-message) cat "$HIST" ;;
  capture-pane) cat "$PANE" ;;
  *) exit 0 ;;
esac
EOF
chmod +x "$FAKE/tmux"
log="$TMP/.orch/run/pane-worker.log"
mkdir -p "$(dirname "$log")"
printf 'xy' >"$log"
saved_path="$PATH"
export ORCH_TMUX=1 ORCH_REPO="$TMP" PATH="$FAKE:$PATH"
assert_eq "$(orch_graph_activity_bytes pane-worker)" "2 13" "log and pane bytes stay separate"
printf 'abcd' >"$PANE"
assert_eq "$(orch_graph_activity_bytes pane-worker)" "2 14" "a longer pane counts as growth"
export ORCH_TMUX=0 PATH="$saved_path"

# A second expiry in the same iteration does not send a second report.
export CDAMUX_AGENT_ID="a-parent463" ORCH_RUN_ID="run-twice" ORCH_REPO="$TMP" ORCH_WORKER_ID=463
orch_graph_silence_report 463 fix 2 0.25 3
orch_graph_silence_report 463 fix 2 0.25 3
inbox="$CDAMUX_HOME/inbox/a-parent463.jsonl"
assert_file "$inbox" "first silence report recorded"
assert_eq "$(wc -l <"$inbox" | tr -d ' ')" "1" "second expiry sends no second report"
assert_eq "$(jq -r .kind "$inbox")" "error" "silence parent kind is error (wakes now)"
assert_contains "$(jq -r .text "$inbox")" "463" "report names the issue"
assert_contains "$(jq -r .text "$inbox")" "fix" "report names the phase"
assert_contains "$(jq -r .text "$inbox")" "0.25" "report names the bound"

# An agent exit of 6 is a failed agent, not the silence signal.
cat >"$FAKE/exit6" <<'EOF'
#!/usr/bin/env bash
exit 6
EOF
chmod +x "$FAKE/exit6"
exit6_wt="$TMP/exit6-wt"
mkdir -p "$exit6_wt"
export ORCH_WORKER_ID=463 ORCH_VERIFY='exit 0' ORCH_MAX_ITER=1 \
  ORCH_AGENT="$FAKE/exit6" ORCH_SILENT_GRAPH_SECS=0.8 ORCH_RUN_ID="run-exit6" \
  CDAMUX_AGENT_ID="a-parent463" ORCH_REPO="$TMP"
: >"$inbox"
set +e
exit6_out="$(orch_loop_worker "$exit6_wt" "$PROMPT" 2>&1)"
exit6_rc=$?
set -e
assert_eq "$exit6_rc" "4" "agent exit 6 is an infra block, not a silence block (ADR-024)"
assert_contains "$exit6_out" "infra: agent exited 6" "agent exit 6 is classified infra"
if [[ "$exit6_out" == *"silent graph"* ]]; then saw_silent=yes; else saw_silent=no; fi
assert_eq "$saw_silent" "no" "agent exit 6 does not send a silence reason"
# The infra block reports once to the parent; it must not read as a silence report.
if [[ "$(cat "$inbox")" == *"silent graph"* ]]; then saw_silent=yes; else saw_silent=no; fi
assert_eq "$saw_silent" "no" "agent exit 6 sends no silence report"
: >"$inbox"

# Regression: a slow poll (loaded host) outlasts the bound while the agent exits.
# An exited agent is never silent. The sampler is slowed on purpose, so the
# outcome does not depend on host load.
cat >"$FAKE/short-agent" <<'EOF'
#!/usr/bin/env bash
# Waits for the sampler to release it, then exits with no output.
i=0
while [ ! -f "$ORCH_REPO/release" ] && [ "$i" -lt 1000 ]; do sleep 0.02; i=$((i + 1)); done
exit 0
EOF
chmod +x "$FAKE/short-agent"
slow_wt="$TMP/slow-wt"
slow_tmp="$TMP/slow-tmp"
mkdir -p "$slow_wt" "$slow_tmp"
slow_calls="$TMP/slow-calls"
: >"$slow_calls"
eval "orch_graph_activity_bytes_real() $(declare -f orch_graph_activity_bytes | sed '1d')"
orch_graph_activity_bytes() {
  # First call is the baseline. The next sample outlasts the bound on the clock
  # and does not return until the agent has exited and the watcher recorded it.
  printf 'x' >>"$slow_calls"
  if [ "$(wc -c <"$slow_calls" | tr -d ' ')" -gt 1 ]; then
    "$ORCH_EPOCH_MS_CMD" advance 1200
    : >"$ORCH_REPO/release"
    for _ in $(seq 1 1000); do
      for f in "$slow_tmp"/orch-silent-rc.*; do [ -s "$f" ] && break 2; done
      sleep 0.02
    done
  fi
  orch_graph_activity_bytes_real "$@"
}
export ORCH_WORKER_ID=463 ORCH_VERIFY='exit 0' ORCH_MAX_ITER=1 TMPDIR="$slow_tmp" \
  ORCH_AGENT="$FAKE/short-agent" ORCH_SILENT_GRAPH_SECS=0.8 ORCH_RUN_ID="run-slow" \
  CDAMUX_AGENT_ID="a-parent463" ORCH_REPO="$TMP"
: >"$inbox"
set +e
slow_out="$(orch_loop_worker "$slow_wt" "$PROMPT" 2>&1)"
slow_rc=$?
set -e
assert_eq "$slow_rc" "0" "agent that exits during a slow poll finishes, not silent"
if [[ "$slow_out" == *"silent graph"* ]]; then saw_silent=yes; else saw_silent=no; fi
assert_eq "$saw_silent" "no" "slow poll after agent exit sends no silence reason"
eval "orch_graph_activity_bytes() $(declare -f orch_graph_activity_bytes_real | sed '1d')"
unset TMPDIR

# Silent implement: no fix hop.
cat >"$FAKE/sleep-agent" <<'EOF'
#!/usr/bin/env bash
# Silent past the bound on the virtual clock, then hangs until the watchdog kills it.
"$ORCH_EPOCH_MS_CMD" advance 1000
sleep 30
exit 0
EOF
chmod +x "$FAKE/sleep-agent"
impl_wt="$TMP/impl-wt"
mkdir -p "$impl_wt"
export ORCH_WORKER_ID=463 ORCH_VERIFY='exit 0' ORCH_MAX_ITER=3 \
  ORCH_AGENT="$FAKE/sleep-agent" ORCH_SILENT_GRAPH_SECS=0.8 ORCH_RUN_ID="run-impl"
set +e
impl_out="$(orch_loop_worker "$impl_wt" "$PROMPT" 2>&1)"
impl_rc=$?
set -e
assert_eq "$impl_rc" "6" "silent implement returns blocked"
if [[ "$impl_out" == *"graph fix"* ]]; then saw_fix=yes; else saw_fix=no; fi
assert_eq "$saw_fix" "no" "silent implement does not schedule graph fix"
assert_contains "$impl_out" "silent graph implement 1/3 (0.8s)" "implement reason names phase and bound"
assert_eq "$(cat "$TMP/.orch/run/463.status")" "blocked|silent graph implement 1/3 (0.8s)" \
  "implement phase blocked"
assert_eq "$(jq -r .kind "$inbox")" "error" "implement silence is kind=error"
assert_eq "$(wc -l <"$inbox" | tr -d ' ')" "1" "implement silence adds one report"

# Silent fix: one report, no third hop.
cat >"$FAKE/fix-agent" <<'EOF'
#!/usr/bin/env bash
nfile="${ORCH_REPO}/.orch/run/fix-count"
mkdir -p "$(dirname "$nfile")"
n=0
[ -f "$nfile" ] && n="$(cat "$nfile")"
n=$((n + 1))
printf '%s\n' "$n" >"$nfile"
if [ "$n" -eq 1 ]; then
  exit 0
fi
"$ORCH_EPOCH_MS_CMD" advance 1000
sleep 30
exit 0
EOF
chmod +x "$FAKE/fix-agent"
fix_wt="$TMP/fix-wt"
mkdir -p "$fix_wt"
export ORCH_WORKER_ID=463 ORCH_VERIFY='exit 1' ORCH_MAX_ITER=3 \
  ORCH_AGENT="$FAKE/fix-agent" ORCH_RUN_ID="run-fix"
: >"$inbox"
set +e
fix_out="$(orch_loop_worker "$fix_wt" "$PROMPT" 2>&1)"
fix_rc=$?
set -e
assert_eq "$fix_rc" "6" "silent fix returns blocked"
assert_contains "$fix_out" "graph fix 2/3" "fix phase started"
if [[ "$fix_out" == *"3/3"* ]]; then saw_next=yes; else saw_next=no; fi
assert_eq "$saw_next" "no" "silent fix does not schedule the next hop"
assert_contains "$fix_out" "silent graph fix 2/3 (0.8s)" "fix reason names phase and bound"
assert_eq "$(cat "$TMP/.orch/run/463.status")" "blocked|silent graph fix 2/3 (0.8s)" \
  "fix phase blocked"
assert_eq "$(wc -l <"$inbox" | tr -d ' ')" "1" "silent fix sends one report"
assert_eq "$(jq -r .kind "$inbox")" "error" "fix report kind is error"
assert_contains "$(jq -r .text "$inbox")" "silent graph fix 2/3 (0.8s)" "fix report text"

# Log growth before the bound: the fix phase continues and verify can pass.
cat >"$FAKE/grow-agent" <<'EOF'
#!/usr/bin/env bash
nfile="${ORCH_REPO}/.orch/run/grow-count"
log="${ORCH_REPO}/.orch/run/${ORCH_WORKER_ID}.log"
mkdir -p "$(dirname "$nfile")"
n=0
[ -f "$nfile" ] && n="$(cat "$nfile")"
n=$((n + 1))
printf '%s\n' "$n" >"$nfile"
if [ "$n" -eq 1 ]; then
  exit 0
fi
i=0
while [ "$i" -lt 6 ]; do
  printf 'tick\n' >>"$log"
  "$ORCH_EPOCH_MS_CMD" seen
  "$ORCH_EPOCH_MS_CMD" advance 500
  i=$((i + 1))
done
exit 0
EOF
chmod +x "$FAKE/grow-agent"
grow_wt="$TMP/grow-wt"
mkdir -p "$grow_wt"
export ORCH_WORKER_ID=463 ORCH_MAX_ITER=2 ORCH_AGENT="$FAKE/grow-agent" \
  ORCH_VERIFY='f="$ORCH_REPO/.orch/run/vcount"; n=0; [ -f "$f" ] && n=$(cat "$f"); n=$((n+1)); mkdir -p "$(dirname "$f")"; printf "%s\n" "$n" >"$f"; [ "$n" -ge 2 ]' \
  ORCH_RUN_ID="run-grow" ORCH_SILENT_GRAPH_SECS=0.8
: >"$inbox"
set +e
grow_out="$(orch_loop_worker "$grow_wt" "$PROMPT" 2>&1)"
grow_rc=$?
set -e
assert_eq "$grow_rc" "0" "growing log lets the fix phase finish"
assert_contains "$grow_out" "graph fix" "growing log stays in graph fix"
if [[ "$grow_out" == *"silent graph"* ]]; then saw_silent=yes; else saw_silent=no; fi
assert_eq "$saw_silent" "no" "growing log does not trip the watchdog"

# Regression (run 20261218T235203Z #673): `claude -p` prints only when it exits, so
# a working fix agent leaves the log and pane at 0 new bytes. Edits in its worktree
# are the only sign of life and must reset the clock.
cat >"$FAKE/edit-agent" <<'EOF'
#!/usr/bin/env bash
nfile="${ORCH_REPO}/.orch/run/edit-count"
mkdir -p "$(dirname "$nfile")"
n=0
[ -f "$nfile" ] && n="$(cat "$nfile")"
n=$((n + 1))
printf '%s\n' "$n" >"$nfile"
if [ "$n" -eq 1 ]; then
  exit 0
fi
i=0
while [ "$i" -lt 6 ]; do
  printf 'edit %s\n' "$i" >"$PWD/edited-$i.txt"
  "$ORCH_EPOCH_MS_CMD" seen
  "$ORCH_EPOCH_MS_CMD" advance 500
  i=$((i + 1))
done
exit 0
EOF
chmod +x "$FAKE/edit-agent"
edit_wt="$TMP/edit-wt"
mkdir -p "$edit_wt"
export ORCH_WORKER_ID=463 ORCH_MAX_ITER=2 ORCH_AGENT="$FAKE/edit-agent" \
  ORCH_VERIFY='f="$ORCH_REPO/.orch/run/ecount"; n=0; [ -f "$f" ] && n=$(cat "$f"); n=$((n+1)); mkdir -p "$(dirname "$f")"; printf "%s\n" "$n" >"$f"; [ "$n" -ge 2 ]' \
  ORCH_RUN_ID="run-edit" ORCH_SILENT_GRAPH_SECS=0.8
: >"$inbox"
set +e
edit_out="$(orch_loop_worker "$edit_wt" "$PROMPT" 2>&1)"
edit_rc=$?
set -e
assert_eq "$edit_rc" "0" "worktree edits with a silent log let the fix phase finish"
if [[ "$edit_out" == *"silent graph"* ]]; then saw_silent=yes; else saw_silent=no; fi
assert_eq "$saw_silent" "no" "worktree edits are not silence"

# Verify with no output is not watched: a product failure still schedules graph fix.
cat >"$FAKE/ok-agent" <<'EOF'
#!/usr/bin/env bash
exit 0
EOF
chmod +x "$FAKE/ok-agent"
ver_wt="$TMP/ver-wt"
mkdir -p "$ver_wt"
export ORCH_WORKER_ID=463 ORCH_MAX_ITER=2 ORCH_AGENT="$FAKE/ok-agent" \
  ORCH_VERIFY='sleep 1.2; exit 1' ORCH_SILENT_GRAPH_SECS=0.8 ORCH_RUN_ID="run-verify"
: >"$inbox"
set +e
ver_out="$(orch_loop_worker "$ver_wt" "$PROMPT" 2>&1)"
ver_rc=$?
set -e
assert_eq "$ver_rc" "4" "quiet verify still spends its one same-tier retry, then blocks (ADR-024)"
assert_contains "$ver_out" "graph fix" "quiet verify schedules a fix hop"
if [[ "$ver_out" == *"silent graph"* ]]; then saw_silent=yes; else saw_silent=no; fi
assert_eq "$saw_silent" "no" "verify phase is not watched"
if [[ "$(cat "$inbox")" == *"silent graph"* ]]; then saw_silent=yes; else saw_silent=no; fi
assert_eq "$saw_silent" "no" "quiet verify sends no silence report"

# History shrinks while the log gains a few bytes. A summed counter would fall
# and the short bound would fire on a live agent.
SHBIN="$TMP/shrink-bin"
mkdir -p "$SHBIN"
SHIST="$TMP/hist-shrink.txt"
SPANE="$TMP/pane-shrink.txt"
printf '10000\n' >"$SHIST"
printf 'ab' >"$SPANE"
cat >"$SHBIN/tmux" <<EOF
#!/bin/sh
last=""
for a in "\$@"; do last="\$a"; done
case "\$1" in
  has-session) exit 0 ;;
  display-message)
    case "\$last" in
      *history_bytes*) cat "$SHIST" ;;
      *) printf '1\n' ;;
    esac
    ;;
  capture-pane) cat "$SPANE" ;;
  respawn-pane) sh -c "\$last" ;;
  *) exit 0 ;;
esac
EOF
chmod +x "$SHBIN/tmux"
cat >"$FAKE/shrink-agent" <<EOF
#!/usr/bin/env bash
log="\${ORCH_REPO}/.orch/run/\${ORCH_WORKER_ID}.log"
"$FAKE/vclock" advance 1000
printf '10\n' >"$SHIST"
printf 'xy\n' >>"\$log"
"$FAKE/vclock" seen
"$FAKE/vclock" advance 1000
exit 0
EOF
chmod +x "$FAKE/shrink-agent"
shrink_wt="$TMP/shrink-wt"
mkdir -p "$shrink_wt"
export ORCH_WORKER_ID=4631 ORCH_MAX_ITER=1 ORCH_AGENT="$FAKE/shrink-agent" \
  ORCH_VERIFY='exit 0' ORCH_TMUX=1 PATH="$SHBIN:$saved_path" \
  ORCH_SILENT_GRAPH_SECS=1.5 ORCH_RUN_ID="run-shrink"
: >"$inbox"
set +e
shrink_out="$(orch_loop_worker "$shrink_wt" "$PROMPT" 2>&1)"
shrink_rc=$?
set -e
assert_eq "$shrink_rc" "0" "history shrink plus a few log bytes does not trip the watchdog"
if [[ "$shrink_out" == *"silent graph"* ]]; then saw_silent=yes; else saw_silent=no; fi
assert_eq "$saw_silent" "no" "shrinking history with a growing log is not silence"
export ORCH_TMUX=0 PATH="$saved_path"

summary
