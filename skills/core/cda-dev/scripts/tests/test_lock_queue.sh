#!/usr/bin/env bash
# PLAN-549 (ADR-020 decision 4, amended 2026-12-11): the holder of .orch/orch.lock drains
# queued jobs into its pool and the job's lines reach its requester. Units (lib/queue.sh)
# only. The holders (`cdamux run`), the launcher (`--queue`), its drain waiter and the #462
# fallback are covered in Rust: run_drain_tests.rs, run_queue_cli.rs, run_cli.rs.
set -euo pipefail
TROOT="$(cd "$(dirname "$0")" && pwd)"
SCRIPTS="$(cd "$TROOT/.." && pwd)"
# shellcheck source=helpers.sh
source "$TROOT/helpers.sh"

for c in flock jq git; do
  command -v "$c" >/dev/null 2>&1 || { echo "skip: $c not installed"; exit 0; }
done

TMP="$(cd "$(mktemp -d)" && pwd -P)"
STUB="$TMP/stub"
mkdir -p "$STUB"
_ORIG_PATH="$PATH"
HOLDER="" RUN_PID="" SLEEPER=""
cleanup() {
  PATH="$_ORIG_PATH"
  [ -z "$HOLDER" ] || kill "$HOLDER" 2>/dev/null || true
  [ -z "$SLEEPER" ] || kill "$SLEEPER" 2>/dev/null || true
  [ -z "$RUN_PID" ] || kill -KILL -- "-$RUN_PID" 2>/dev/null || true
  # Drain waiters run in their own session; every one names a repo under $TMP.
  pkill -f -- "--repo $TMP" 2>/dev/null || true
  git -C "$TMP/repo" worktree prune 2>/dev/null || true
  rm -rf "$TMP"
}
trap cleanup EXIT

orch_test_stub_cdamux "$TMP"
export CDAMUX_HOME="$TMP/cdamux"
export ORCH_QUEUE_POLL_SECS=0.1 ORCH_QUEUE_WAIT_POLL=0.1 ORCH_QUEUE_WAIT_SECS=60
# Queue take asks gh which issues are held when GH_REPO is set.
# Blocker cases point GH_REPO at a stub repo themselves.
unset GH_REPO

# shellcheck source=../lib/worktree.sh
source "$SCRIPTS/lib/worktree.sh"
# shellcheck source=../lib/loop.sh
source "$SCRIPTS/lib/loop.sh"
# shellcheck source=../lib/progress.sh
source "$SCRIPTS/lib/progress.sh"
# shellcheck source=../lib/frontier.sh
source "$SCRIPTS/lib/frontier.sh"
# shellcheck source=../lib/queue.sh
source "$SCRIPTS/lib/queue.sh"

inbox() { cat "$CDAMUX_HOME/inbox/$1.jsonl" 2>/dev/null || true; }
# Kinds of the inbox lines of $1 whose text contains $2 (comma-joined).
kinds() { inbox "$1" | jq -r --arg t "$2" 'select(.text | contains($t)) | .kind' | paste -sd, -; }
# Retry shell condition $1 for up to $2 s (default 60).
wait_for() {
  local end=$((SECONDS + ${2:-60}))
  until eval "$1"; do
    [ "$SECONDS" -lt "$end" ] || return 1
    sleep 0.1
  done
}
pass() { PASSES=$((PASSES + 1)); }
fail() { FAILS=$((FAILS + 1)); printf 'FAIL %s\n' "$1" >&2; }
expect_fail() {
  local msg="$1"
  shift
  if "$@" >/dev/null 2>&1; then fail "$msg"; else pass; fi
}
# mkjob PATH ID MODE ISSUES_JSON PR REQUESTER
mkjob() {
  mkdir -p "$(dirname "$1")"
  jq -cn --arg id "$2" --arg mode "$3" --argjson issues "$4" --arg pr "$5" --arg req "$6" \
    '{id:$id, created:"x", mode:$mode, issues:$issues, pr:$pr, requester:$req, env:{}}' >"$1"
}
jobs_left() { find "$1/.orch/queue" -name '*.json' -not -path '*/bad/*' 2>/dev/null | wc -l | tr -d ' '; }

###############################################################################
echo "# unit: enqueue writes one valid job; bad env / mode / PR are refused"
U="$TMP/unit"
mkdir -p "$U"
export ORCH_REPO="$U" ORCH_RUN_ID="run-unit" ORCH_ROOT="$SCRIPTS" ORCH_PROGRESS=0
Q="$U/.orch/queue"
id="$(orch_queue_enqueue ready-pickup "" a-req '{"ORCH_MAX_ITER":"2"}' 11 12)"
assert_file "$Q/$id.json" "job file written"
assert_eq "$(jq -c .issues "$Q/$id.json")" '["11","12"]' "issues recorded"
assert_eq "$(jq -r .requester "$Q/$id.json")" "a-req" "requester recorded"
assert_eq "$(find "$Q" -name '.tmp*' | wc -l | tr -d ' ')" "0" "no temp file left"
expect_fail "lock / run vars are not job env" orch_queue_enqueue ready-pickup "" a-req '{"ORCH_RUN_ID":"x"}' 11
expect_fail "unknown mode refused" orch_queue_enqueue intake "" a-req '{}' 11
expect_fail "non-numeric PR refused" orch_queue_enqueue pr-fix "abc" a-req '{}'
expect_fail "path-like issue id refused" orch_queue_enqueue ready-pickup "" a-req '{}' "../x"
rm -rf "$Q"

echo "# unit: an invalid job file goes to bad/, is reported once and never runs"
mkjob "$Q/20261211T000000Z-0000abcd.json" 20261211T000000Z-0000abcd ready-pickup '["../x"]' "" a-bad
jq -c '.env = {"LD_PRELOAD":"/x.so"}' <<<'{"id":"20261211T000000Z-0000abce","created":"x","mode":"ready-pickup","issues":["5"],"pr":"","requester":"a-bad"}' \
  >"$Q/20261211T000000Z-0000abce.json"
ORCH_OWN_IDS=() ORCH_QUEUE_PENDING=()
orch_queue_take 2>/dev/null || true
assert_file "$Q/bad/20261211T000000Z-0000abcd.json" "bad issue id moved to bad/"
assert_file "$Q/bad/20261211T000000Z-0000abce.json" "env key outside the allowlist moved to bad/"
assert_eq "${#ORCH_QUEUE_PENDING[@]}" "0" "nothing pending from invalid files"
assert_eq "$(kinds a-bad rejected)" "error,error" "requester told once per rejected file"
rm -rf "$Q"

echo "# unit: dedupe — own ids, other runs' claims, the same issue twice"
ORCH_OWN_IDS=(7) ORCH_QUEUE_PENDING=()
j1="$(orch_queue_enqueue ready-pickup "" a-d1 '{}' 7 8)"
mkjob "$Q/claimed/run-other/20261211T000001Z-0000beef.json" 20261211T000001Z-0000beef ready-pickup '["9"]' "" a-x
echo "$$" >"$Q/claimed/run-other/20261211T000001Z-0000beef.json.9.pid"
orch_queue_take 2>/dev/null
assert_eq "${ORCH_QUEUE_PENDING[*]}" "$Q/claimed/run-unit/$j1.json|8" "only #8 of the first job is pending"
assert_eq "$(kinds a-d1 '#7 not queued: already in run run-unit')" "report" "own id: one report"
assert_file "$Q/claimed/run-unit/$j1.json.7.done" "dropped id marked done"
j2="$(orch_queue_enqueue ready-pickup "" a-d2 '{}' 9 8)"
orch_queue_take 2>/dev/null
assert_eq "$(kinds a-d2 '#9 not queued: already in run run-other')" "report" "claimed by another run: report"
assert_eq "$(kinds a-d2 '#8 not queued: already in run run-unit')" "report" "pending in this run: report"
assert_eq "$(test -e "$Q/claimed/run-unit/$j2.json" && echo kept || echo deleted)" "deleted" "emptied job deleted"
assert_eq "${#ORCH_QUEUE_PENDING[@]}" "1" "still one pending entry"
rm -rf "$Q"

echo "# unit: a queued issue held by an open blocker → one error, not run"
cat >"$STUB/gh" <<'EOF'
#!/usr/bin/env bash
case "$*" in
  *"issue view 20 "*"--json body"*) echo '{"body":"Blocked by: #9"}' ;;
  *"issue view 9 "*"--json state"*) echo OPEN ;;
  *"issue view"*"--json body"*) echo '{"body":""}' ;;
  *) exit 0 ;;
esac
EOF
chmod +x "$STUB/gh"
ORCH_OWN_IDS=() ORCH_QUEUE_PENDING=()
jf="$(orch_queue_enqueue ready-pickup "" a-fr '{}' 20 21)"
PATH="$STUB:$PATH" GH_REPO=stub/repo orch_queue_take 2>/dev/null
assert_eq "${ORCH_QUEUE_PENDING[*]}" "$Q/claimed/run-unit/$jf.json|21" "held #20 dropped, #21 pending"
assert_eq "$(kinds a-fr '#20 held: blocked by open #9')" "error" "requester gets one error naming the blocker"
rm -rf "$Q" "$STUB/gh"

echo "# unit: stale claims requeued, a claim with a live worker kept"
sleep 0 &
dead=$!
wait "$dead"
sleep 30 &
SLEEPER=$!
DJ=20261211T000002Z-0000dead LJ=20261211T000003Z-00001e1e
mkjob "$Q/claimed/run-dead/$DJ.json" "$DJ" ready-pickup '["40","41"]' "" a-st
echo "$dead" >"$Q/claimed/run-dead/$DJ.json.41.pid"
: >"$Q/claimed/run-dead/$DJ.json.40.done"
mkjob "$Q/claimed/run-live/$LJ.json" "$LJ" ready-pickup '["42"]' "" a-st
echo "$SLEEPER" >"$Q/claimed/run-live/$LJ.json.42.pid"
orch_queue_requeue_stale 2>/dev/null
assert_file "$Q/$DJ.json" "dead run's claim back in the queue"
assert_file "$Q/$DJ.json.40.done" "its done marker travels with it"
assert_eq "$(test -d "$Q/claimed/run-dead" && echo left || echo gone)" "gone" "empty claim dir removed"
assert_file "$Q/claimed/run-live/$LJ.json" "claim with a live worker pid stays (crash, #550)"
ORCH_OWN_IDS=() ORCH_QUEUE_PENDING=()
orch_queue_take 2>/dev/null
assert_eq "${ORCH_QUEUE_PENDING[*]}" "$Q/claimed/run-unit/$DJ.json|41" "requeued job skips the id already done"
kill "$SLEEPER" 2>/dev/null || true
wait "$SLEEPER" 2>/dev/null || true
SLEEPER=""
orch_queue_requeue_stale 2>/dev/null
assert_file "$Q/$LJ.json" "requeued once its worker is gone"
rm -rf "$Q"

echo "# unit: two-id job ends once, after the second terminal line; no .rc → error"
export CDAMUX_AGENT_ID=a-holder
FJ=20261211T000004Z-0000f1f1
F="$Q/claimed/run-unit/$FJ.json"
mkjob "$F" "$FJ" ready-pickup '["31","32"]' "" a-fin
mkdir -p "$U/.orch/run"
echo 0 >"$U/.orch/run/31.rc"
echo "done|ok" >"$U/.orch/run/31.status"
out="$(ORCH_JOB_REQUESTER=a-fin orch_job_finalize "$F" 31 2>/dev/null)"
assert_contains "$out" "summary #31 done — ok" "summary line in the holder's log"
assert_file "$F" "job kept while #32 runs"
assert_eq "$(kinds a-fin finished)" "" "no job-end line yet"
out="$(ORCH_JOB_REQUESTER=a-fin orch_job_finalize "$F" 32 2>/dev/null)"
assert_eq "$(kinds a-fin 'worker #32 error: no worker status file')" "error" "no .rc → requester error"
assert_eq "$(kinds a-fin "job $FJ finished in run run-unit")" "report" "one job-end report"
assert_eq "$(test -e "$F" && echo kept || echo deleted)" "deleted" "job file deleted after the last id"
assert_eq "$(find "$Q" -type f | wc -l | tr -d ' ')" "0" "markers and pid files gone"
assert_eq "$(inbox a-holder)" "" "the holder's parent gets none of the job's lines"
unset CDAMUX_AGENT_ID ORCH_REPO ORCH_RUN_ID
rm -rf "$U"

###############################################################################
# The launcher and drain-waiter scenarios moved to Rust (the shim only maps flags):
# cdamux-core run_drain_tests.rs and cdamux-cli tests/run_queue_cli.rs.

summary
