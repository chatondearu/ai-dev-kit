#!/usr/bin/env bash
# Host-wide heavy verify lock (#637): gate and `heavy` commands take a slot,
# light commands do not, a dead pid is reaped, the queue shows phase=verify-wait.
set -euo pipefail
TROOT="$(cd "$(dirname "$0")" && pwd)"
SCRIPTS="$(cd "$TROOT/.." && pwd)"
REPO="$(cd "$TROOT/../../../../.." && pwd)"
# shellcheck source=helpers.sh
source "$TROOT/helpers.sh"
# shellcheck source=../lib/verify.sh
source "$TROOT/../lib/verify.sh"
# shellcheck source=../lib/heavy-lock.sh
source "$TROOT/../lib/heavy-lock.sh"
# shellcheck source=../lib/progress.sh
source "$TROOT/../lib/progress.sh"
# shellcheck source=../lib/agents.sh
source "$TROOT/../lib/agents.sh"
# shellcheck source=../lib/graph.sh
source "$TROOT/../lib/graph.sh"
export ORCH_GRAPH=0 ORCH_PROGRESS=0 ORCH_TMUX=0

TMP="$(mktemp -d)"
PIDS=""
cleanup() {
  local p
  for p in $PIDS; do
    kill -9 "$p" 2>/dev/null || true
    wait "$p" 2>/dev/null || true
  done
  rm -rf "$TMP"
}
trap cleanup EXIT

assert_heavy() {
  local role="$1" cmd="$2" want="$3" msg="$4" got=0
  if orch_step_is_heavy "$role" "$cmd"; then
    got=1
  fi
  assert_eq "$got" "$want" "$msg"
}

ms_of() {
  [ -f "$1" ] || return 0
  tr -cd '0-9' <"$1"
}

# 0 when some process published slot-<index>.<pid>/pid.
slot_held() {
  local index="$1" f
  for f in "$CDAMUX_HOME"/heavy/slot-"$index".*/pid; do
    [ -f "$f" ] && return 0
  done
  return 1
}

stop_pids() {
  local p
  for p in $PIDS; do
    kill -9 "$p" 2>/dev/null || true
    wait "$p" 2>/dev/null || true
  done
  PIDS=""
  rm -rf "$CDAMUX_HOME/heavy"
}

# $1 role, $2 name, $3 sleep seconds. Start timestamp is inside the command,
# so it is inside the slot when the step is heavy.
start_step() {
  local role="$1" name="$2" secs="$3"
  bash -c 'source "$1"; source "$2"; ORCH_VERIFY="$3" orch_run_verify "$4" "$5"' \
    _ "$SCRIPTS/lib/verify.sh" "$SCRIPTS/lib/heavy-lock.sh" \
    "date +%s%3N > '$TMP/$name.start'; sleep $secs; date +%s%3N > '$TMP/$name.end'" \
    "$TMP" "$role" >"$TMP/$name.out" 2>"$TMP/$name.err" &
  STEP_PID=$!
  PIDS="$PIDS $STEP_PID"
}

wait_pids() {
  local n=0 p alive
  while [ "$n" -lt 80 ]; do
    alive=0
    for p in "$@"; do
      if kill -0 "$p" 2>/dev/null; then
        alive=1
      fi
    done
    [ "$alive" = 0 ] && return 0
    sleep 0.1
    n=$((n + 1))
  done
  return 1
}

overlaps() {
  local a0="$1" a1="$2" b0="$3" b1="$4"
  [ "$a0" -lt "$b1" ] && [ "$b0" -lt "$a1" ]
}

echo "# slots and the heavy marker"
unset ORCH_HEAVY_SLOTS
assert_eq "$(orch_heavy_slots)" "1" "default ORCH_HEAVY_SLOTS is 1"
assert_eq "$(ORCH_HEAVY_SLOTS=4 orch_heavy_slots)" "4" "ORCH_HEAVY_SLOTS overrides"
assert_eq "$(ORCH_HEAVY_SLOTS=0 orch_heavy_slots)" "1" "zero falls back to 1"
assert_eq "$(ORCH_HEAVY_SLOTS=08 orch_heavy_slots)" "1" "leading zero falls back to 1"
assert_eq "$(ORCH_HEAVY_SLOTS=foo orch_heavy_slots)" "1" "non-numeric falls back to 1"
assert_heavy gate "echo ok" 1 "gate is heavy"
assert_heavy merge "echo ok" 1 "merge is heavy"
assert_heavy worker "echo ok" 0 "a plain worker command is light"
assert_heavy worker "echo heavy metal" 0 "heavy in the middle is not a marker"
assert_heavy worker "heavy echo ok" 1 "leading heavy marks the command"
assert_heavy worker $'echo a\nheavy\necho b' 1 "a heavy line marks the command"
assert_eq "$(orch_heavy_strip "heavy echo ok")" "echo ok" "leading heavy is stripped"
assert_eq "$(orch_heavy_strip "heavy: echo ok")" "echo ok" "heavy: is stripped"
assert_eq "$(orch_heavy_strip $'echo a\nheavy\n  heavy echo b\necho c')" $'echo a\necho b\necho c' "marker lines are removed"
assert_eq "$(orch_heavy_strip "echo heavy metal")" "echo heavy metal" "a non-marker is unchanged"
assert_eq "$(orch_heavy_strip $'heavy\techo ok')" "echo ok" "a tab after heavy is stripped"
if _orch_verify_is_allowed "$(orch_heavy_strip "heavy bash scripts/verify.sh")"; then
  PASSES=$((PASSES + 1))
else
  FAILS=$((FAILS + 1))
  printf 'FAIL heavy prefix dropped the command off the allowlist\n' >&2
fi
assert_contains "$(cat "$SCRIPTS/orch.sh")" 'source "$ROOT/lib/heavy-lock.sh"' "orch.sh sources the heavy lock"
assert_contains "$(cat "$SCRIPTS/headless.sh")" 'source "$ROOT/lib/heavy-lock.sh"' "headless.sh sources the heavy lock"
assert_contains "$(cat "$SCRIPTS/lib/verify.sh")" "orch_heavy_exec" "verify runs heavy steps through the lock"
assert_contains "$(cat "$REPO/doc/orchestration.md")" "ORCH_HEAVY_SLOTS" "orchestration.md documents the lock"
assert_contains "$(cat "$REPO/doc/configuration.md")" "ORCH_HEAVY_SLOTS" "configuration.md documents ORCH_HEAVY_SLOTS"
assert_contains "$(cat "$REPO/doc/orchestration.md")" "phase=verify-wait" "orchestration.md documents the wait phase"

echo "# a dead holder is reaped"
bash -c 'source "$1"; orch_heavy_acquire; sleep 30' _ "$SCRIPTS/lib/heavy-lock.sh" >/dev/null 2>&1 &
holder=$!
PIDS="$PIDS $holder"
seen=0
i=0
while [ "$i" -lt 40 ]; do
  if slot_held 1; then
    seen=1
    break
  fi
  sleep 0.05
  i=$((i + 1))
done
assert_eq "$seen" "1" "holder wrote its pid"
kill -9 "$holder" 2>/dev/null || true
wait "$holder" 2>/dev/null || true
PIDS=""
t0="$(date +%s)"
orch_heavy_acquire
t1="$(date +%s)"
orch_heavy_release
if [ $((t1 - t0)) -le 3 ]; then
  PASSES=$((PASSES + 1))
else
  FAILS=$((FAILS + 1))
  printf 'FAIL dead pid was not reaped within 3s\n' >&2
fi
left=0
for d in "$CDAMUX_HOME"/heavy/slot-*; do
  [ -e "$d" ] || continue
  left=1
done
[ "$left" = 0 ] && PASSES=$((PASSES + 1)) || {
  FAILS=$((FAILS + 1))
  printf 'FAIL slot left after release\n' >&2
}

echo "# reaping a dead pid leaves a live successor in place"
rm -rf "$CDAMUX_HOME/heavy"
bash -c 'sleep 30' >/dev/null 2>&1 &
dead_pid=$!
kill -9 "$dead_pid" 2>/dev/null || true
wait "$dead_pid" 2>/dev/null || true
mkdir -p "$CDAMUX_HOME/heavy/slot-1.$dead_pid" "$CDAMUX_HOME/heavy/slot-1.$$"
printf '%s\n' "$dead_pid" >"$CDAMUX_HOME/heavy/slot-1.$dead_pid/pid"
printf '%s\n' "$$" >"$CDAMUX_HOME/heavy/slot-1.$$/pid"
set +e
bash -c 'source "$1"; _orch_heavy_try_slot "$2" 1 42424242 >/dev/null' \
  _ "$SCRIPTS/lib/heavy-lock.sh" "$CDAMUX_HOME/heavy"
reap_rc=$?
set -e
assert_eq "$reap_rc" "1" "a live successor keeps the slot"
[ -d "$CDAMUX_HOME/heavy/slot-1.$$" ] && PASSES=$((PASSES + 1)) || {
  FAILS=$((FAILS + 1))
  printf 'FAIL reaper removed the live successor\n' >&2
}
[ ! -d "$CDAMUX_HOME/heavy/slot-1.$dead_pid" ] && PASSES=$((PASSES + 1)) || {
  FAILS=$((FAILS + 1))
  printf 'FAIL dead pid directory was not reaped\n' >&2
}
[ ! -d "$CDAMUX_HOME/heavy/slot-1.42424242" ] && PASSES=$((PASSES + 1)) || {
  FAILS=$((FAILS + 1))
  printf 'FAIL waiter kept a slot beside a live holder\n' >&2
}
rm -rf "$CDAMUX_HOME/heavy"

echo "# a bare heavy marker does not pass verify"
set +e
ORCH_VERIFY=heavy orch_run_verify "$TMP" worker >"$TMP/bare.out" 2>"$TMP/bare.err"
bare_rc=$?
set -e
assert_eq "$bare_rc" "1" "bare heavy does not pass verify"
assert_contains "$(cat "$TMP/bare.err")" "heavy marker left no command" "bare heavy says why"
if slot_held 1; then
  FAILS=$((FAILS + 1))
  printf 'FAIL bare heavy took a slot\n' >&2
else
  PASSES=$((PASSES + 1))
fi

echo "# two heavy steps serialise; two light steps overlap"
export ORCH_HEAVY_SLOTS=1
rm -f "$TMP"/*.start "$TMP"/*.end
start_step gate a 1
p1=$STEP_PID
start_step gate b 1
p2=$STEP_PID
if wait_pids "$p1" "$p2"; then
  PASSES=$((PASSES + 1))
else
  FAILS=$((FAILS + 1))
  printf 'FAIL heavy steps did not finish\n' >&2
fi
stop_pids
a0="$(ms_of "$TMP/a.start")"
a1="$(ms_of "$TMP/a.end")"
b0="$(ms_of "$TMP/b.start")"
b1="$(ms_of "$TMP/b.end")"
if [ -n "$a0" ] && [ -n "$a1" ] && [ -n "$b0" ] && [ -n "$b1" ] && ! overlaps "$a0" "$a1" "$b0" "$b1"; then
  PASSES=$((PASSES + 1))
else
  FAILS=$((FAILS + 1))
  printf 'FAIL heavy steps overlapped a=%s-%s b=%s-%s\n' "$a0" "$a1" "$b0" "$b1" >&2
fi

rm -f "$TMP"/*.start "$TMP"/*.end
start_step worker c 1
p1=$STEP_PID
start_step worker d 1
p2=$STEP_PID
if wait_pids "$p1" "$p2"; then
  PASSES=$((PASSES + 1))
else
  FAILS=$((FAILS + 1))
  printf 'FAIL light steps did not finish\n' >&2
fi
stop_pids
c0="$(ms_of "$TMP/c.start")"
c1="$(ms_of "$TMP/c.end")"
d0="$(ms_of "$TMP/d.start")"
d1="$(ms_of "$TMP/d.end")"
if [ -n "$c0" ] && [ -n "$c1" ] && [ -n "$d0" ] && [ -n "$d1" ] && overlaps "$c0" "$c1" "$d0" "$d1"; then
  PASSES=$((PASSES + 1))
else
  FAILS=$((FAILS + 1))
  printf 'FAIL light steps did not overlap c=%s-%s d=%s-%s\n' "$c0" "$c1" "$d0" "$d1" >&2
fi

echo "# ORCH_HEAVY_SLOTS=2 lets two heavy steps overlap"
export ORCH_HEAVY_SLOTS=2
rm -f "$TMP"/*.start "$TMP"/*.end
start_step gate e 1
p1=$STEP_PID
start_step gate f 1
p2=$STEP_PID
if wait_pids "$p1" "$p2"; then
  PASSES=$((PASSES + 1))
else
  FAILS=$((FAILS + 1))
  printf 'FAIL two-slot steps did not finish\n' >&2
fi
stop_pids
e0="$(ms_of "$TMP/e.start")"
e1="$(ms_of "$TMP/e.end")"
f0="$(ms_of "$TMP/f.start")"
f1="$(ms_of "$TMP/f.end")"
if [ -n "$e0" ] && [ -n "$e1" ] && [ -n "$f0" ] && [ -n "$f1" ] && overlaps "$e0" "$e1" "$f0" "$f1"; then
  PASSES=$((PASSES + 1))
else
  FAILS=$((FAILS + 1))
  printf 'FAIL two slots did not overlap e=%s-%s f=%s-%s\n' "$e0" "$e1" "$f0" "$f1" >&2
fi
unset ORCH_HEAVY_SLOTS

echo "# waiting publishes phase=verify-wait, and heartbeats prefer it"
export ORCH_HEAVY_SLOTS=1 ORCH_REPO="$TMP"
rm -rf "$CDAMUX_HOME/heavy" "$TMP/.orch"
bash -c 'source "$1"; orch_heavy_acquire; sleep 30' _ "$SCRIPTS/lib/heavy-lock.sh" >/dev/null 2>&1 &
holder=$!
PIDS="$PIDS $holder"
i=0
seen=0
while [ "$i" -lt 40 ]; do
  if slot_held 1; then
    seen=1
    break
  fi
  sleep 0.05
  i=$((i + 1))
done
assert_eq "$seen" "1" "slot held before the waiter starts"
bash -c 'source "$1"; ORCH_WORKER_ID=637 ORCH_REPO="$2" orch_heavy_acquire; orch_heavy_release' \
  _ "$SCRIPTS/lib/heavy-lock.sh" "$TMP" >/dev/null 2>&1 &
waiter=$!
PIDS="$PIDS $waiter"
seen=0
i=0
while [ "$i" -lt 40 ]; do
  if [ -f "$TMP/.orch/run/637.status" ] && grep -q '^verify-wait|' "$TMP/.orch/run/637.status"; then
    seen=1
    break
  fi
  sleep 0.05
  i=$((i + 1))
done
assert_eq "$seen" "1" "waiter status is verify-wait"
printf 'agent|coding\n' >"$TMP/.orch/run/638.status"
export ORCH_HEARTBEAT_IDS="637 638" ORCH_HEARTBEAT_STARTED="$(date +%s)"
assert_contains "$(orch_heartbeat_text)" "phase=verify-wait" "heartbeat prefers verify-wait over a newer sibling"
stop_pids
unset ORCH_WORKER_ID ORCH_HEARTBEAT_IDS

echo "# verify-wait does not count toward the silence watchdog"
FAKE="$TMP/fake"
mkdir -p "$FAKE" "$TMP/wt"
printf 'go\n' >"$TMP/prompt.md"
cat >"$FAKE/quiet-agent" <<'EOF'
#!/usr/bin/env bash
sleep 1.2
exit 0
EOF
chmod +x "$FAKE/quiet-agent"
mkdir -p "$TMP/.orch/run"
printf 'verify-wait|waiting for heavy lock\n' >"$TMP/.orch/run/639.status"
export ORCH_WORKER_ID=639 ORCH_REPO="$TMP" ORCH_AGENT="$FAKE/quiet-agent" \
  ORCH_SILENT_GRAPH_SECS=0.4 ORCH_RUN_ID="run-heavy-wait"
set +e
orch_graph_watch_agent "$TMP/wt" "$TMP/prompt.md" implement 1 1
quiet_rc=$?
set -e
assert_eq "$quiet_rc" "0" "verify-wait does not trip the silence watchdog"
assert_eq "${ORCH_SILENT_REASON:-}" "" "no silence reason while phase is verify-wait"

echo "# untrusted keeps a heavy marker on an allowlisted slice"
H="$TMP/heavy-untrusted"
mkdir -p "$H/scripts"
printf 'printf check-ran > ran.log\nexit 0\n' >"$H/scripts/check.sh"
printf 'printf verify-ran > ran.log\nexit 0\n' >"$H/scripts/verify.sh"
cat >"$H/AGENTS.md" <<'EOF'
verify-slice: heavy bash scripts/check.sh
verify: bash scripts/verify.sh
EOF
resolved="$(ORCH_VERIFY_TRUST=untrusted orch_resolve_verify "$H" worker)"
assert_eq "$resolved" "heavy bash scripts/check.sh" "untrusted resolve keeps the heavy marker"
assert_heavy worker "$resolved" 1 "untrusted marked slice is heavy"
export ORCH_HEAVY_SLOTS=1
rm -rf "$CDAMUX_HOME/heavy"
bash -c 'source "$1"; orch_heavy_acquire; sleep 30' _ "$SCRIPTS/lib/heavy-lock.sh" >/dev/null 2>&1 &
holder=$!
PIDS="$PIDS $holder"
i=0
seen=0
while [ "$i" -lt 40 ]; do
  if slot_held 1; then
    seen=1
    break
  fi
  sleep 0.05
  i=$((i + 1))
done
assert_eq "$seen" "1" "slot held before the untrusted slice starts"
ORCH_VERIFY_TRUST=untrusted orch_run_verify "$H" worker >"$H/run.out" 2>"$H/run.err" &
runner=$!
PIDS="$PIDS $runner"
i=0
while [ "$i" -lt 30 ]; do
  if [ -e "$H/ran.log" ] || ! kill -0 "$runner" 2>/dev/null; then
    break
  fi
  i=$((i + 1))
  sleep 0.05
done
if [ "$i" -ge 4 ] && [ ! -e "$H/ran.log" ] && kill -0 "$runner" 2>/dev/null; then
  PASSES=$((PASSES + 1))
else
  FAILS=$((FAILS + 1))
  printf 'FAIL untrusted heavy slice did not wait (polls=%s runner_alive=%s)\n' \
    "$i" "$(kill -0 "$runner" 2>/dev/null && echo 1 || echo 0)" >&2
fi
kill -9 "$holder" 2>/dev/null || true
wait "$holder" 2>/dev/null || true
set +e
wait "$runner"
run_rc=$?
set -e
assert_eq "$run_rc" "0" "untrusted heavy slice exits 0 after the slot frees"
assert_eq "$(cat "$H/ran.log" 2>/dev/null || true)" "check-ran" "untrusted heavy slice runs check.sh"
PIDS=""
rm -rf "$CDAMUX_HOME/heavy"
unset ORCH_HEAVY_SLOTS

F="$TMP/heavy-free"
mkdir -p "$F/scripts"
printf 'printf verify-ran > ran.log\nexit 0\n' >"$F/scripts/verify.sh"
cat >"$F/AGENTS.md" <<'EOF'
verify-slice: heavy printf 'pwned\n' >> pwned.log
verify: bash scripts/verify.sh
EOF
assert_eq "$(ORCH_VERIFY_TRUST=untrusted orch_resolve_verify "$F" worker)" "bash scripts/verify.sh" "heavy free-form still falls through to verify:"

echo "# the grok timeout does not absorb the lock, and verify is after the CLI"
body="$(declare -f orch_grok_bg_wait)"
case "$body" in
  *ORCH_HEAVY*)
    FAILS=$((FAILS + 1))
    printf 'FAIL grok timeout folds in the heavy lock\n' >&2
    ;;
  *) PASSES=$((PASSES + 1)) ;;
esac
fn="$(declare -f orch_graph_worker)"
case "$fn" in
  *orch_graph_watch_agent*orch_run_verify*) PASSES=$((PASSES + 1)) ;;
  *)
    FAILS=$((FAILS + 1))
    printf 'FAIL verify does not run after the agent CLI\n' >&2
    ;;
esac

summary
