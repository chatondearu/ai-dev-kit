#!/usr/bin/env bash
# PLAN-549 (ADR-020 decision 4, amended 2026-12-11): on exit 75 the launcher queues
# the job for the run that holds .orch/orch.lock; the holder drains it into its pool
# and the job's lines reach its requester. Units (lib/queue.sh), the launcher and its
# drain waiter (fake orch), then real orch.sh holders. The #462 fallback (enqueue
# fails) stays in test_lock_retry.sh.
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
echo "# launcher: held lock → one job, 'queued for run', exit 0, one orch call"
L="$TMP/lr"
mkdir -p "$L/.orch"
LOCK="$L/.orch/orch.lock"
FAKE_LOG="$TMP/fake.log"
cat >"$STUB/fake-orch" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "$*" >>"$FAKE_LOG"
case "$*" in
  *"--mode drain"*) rm -f "$FAKE_REPO"/.orch/queue/*.json; exit 0 ;;
esac
printf 'orch: lock held by run %s (%s)\n' "$FAKE_RUN" "$FAKE_REPO/.orch/orch.lock" >&2
exit 75
EOF
chmod +x "$STUB/fake-orch"
export ORCH_LOCK_RETRY_BIN="$STUB/fake-orch" FAKE_LOG FAKE_REPO="$L" FAKE_RUN=20261211T101010Z

hold_lock() {
  rm -f "$TMP/held" "$TMP/release"
  bash -c 'exec 8>"$1"; flock 8; touch "$2"; while [ ! -f "$3" ]; do sleep 0.05; done' \
    _ "$LOCK" "$TMP/held" "$TMP/release" &
  HOLDER=$!
  wait_for '[ -f "$TMP/held" ]' 10 || fail "lock holder did not start"
}
release_lock() {
  touch "$TMP/release"
  wait "$HOLDER" 2>/dev/null || true
  HOLDER=""
}
launch() { # args: requester, orch argv…
  local req="$1"
  shift
  set +e
  out="$(CDAMUX_AGENT_ID="$req" bash "$SCRIPTS/orch-lock-retry.sh" "$@" 2>"$TMP/launch.err")"
  rc=$?
  set -e
}

: >"$FAKE_LOG"
hold_lock
ORCH_SILENT_GRAPH_SECS=900 launch a-l1 --repo "$L" --mode ready-pickup --issue 1 --agent stub-agent --max-iter 3
assert_eq "$rc" "0" "launcher exits 0 on a queued job"
assert_contains "$out" "queued for run $FAKE_RUN" "stdout names the holding run"
assert_eq "$(jobs_left "$L")" "1" "one job file"
jf="$(find "$L/.orch/queue" -maxdepth 1 -name '*.json')"
assert_eq "$(jq -c .env "$jf")" '{"ORCH_SILENT_GRAPH_SECS":"900","ORCH_AGENT":"stub-agent","ORCH_MAX_ITER":"3"}' "env allowlist + argv flags"
assert_eq "$(jq -r .requester "$jf")" "a-l1" "requester is the caller"
assert_eq "$(kinds a-l1 'queued job')" "report" "requester gets one queued report"
sleep 0.6
assert_eq "$(wc -l <"$FAKE_LOG" | tr -d ' ')" "1" "orch called once; no drain while a non-run holds the flock"

echo "# waiter: lingering lock holder exits → exactly one drain run"
release_lock
wait_for '[ "$(jobs_left "$L")" = 0 ]' 20 || fail "drain waiter did not run the job"
assert_eq "$(wc -l <"$FAKE_LOG" | tr -d ' ')" "2" "one drain run after release"
assert_contains "$(tail -n 1 "$FAKE_LOG")" "--mode drain --repo $L" "the waiter runs orch.sh --mode drain"
wait_for '! pgrep -f -- "--drain .* --repo $L" >/dev/null' 10 || fail "waiter did not exit once the job was gone"

echo "# launcher: lock released between the 75 and the enqueue → the job still runs once"
: >"$FAKE_LOG"
launch a-l2 --repo "$L" --mode pr-fix --pr https://github.com/o/r/pull/58/
assert_eq "$rc" "0" "queued"
wait_for '[ "$(jobs_left "$L")" = 0 ]' 20 || fail "free lock: waiter did not drain"
assert_eq "$(grep -c -- '--mode drain' "$FAKE_LOG")" "1" "one drain run"

echo "# waiter: no live holder past ORCH_QUEUE_WAIT_SECS → one error, job kept"
: >"$FAKE_LOG"
hold_lock
echo stuck-run >"$LOCK.run"
ORCH_QUEUE_WAIT_SECS=1 launch a-l3 --repo "$L" --mode ready-pickup --issue 3
wait_for '[ -n "$(kinds a-l3 "still queued")" ]' 20 || fail "no expiry error"
assert_eq "$(kinds a-l3 'still queued')" "error" "requester gets one kind=error"
assert_contains "$(inbox a-l3)" "lock held by run stuck-run" "error names the holding run"
assert_eq "$(jobs_left "$L")" "1" "job stays queued for the next run"
assert_eq "$(grep -c -- '--mode drain' "$FAKE_LOG" || true)" "0" "no drain while held"
rm -f "$L"/.orch/queue/*.json

echo "# waiter: a live holder past the bound (queued, then claimed) → no error"
echo "$HOLDER" >"$L/.orch/queue/holder.pid"
ORCH_QUEUE_WAIT_SECS=1 launch a-l4 --repo "$L" --mode ready-pickup --issue 4
sleep 2.5
assert_eq "$(kinds a-l4 'still queued')" "" "queued behind a live holder: no error"
jf="$(find "$L/.orch/queue" -maxdepth 1 -name '*.json')"
mkdir -p "$L/.orch/queue/claimed/run-live"
mv "$jf" "$L/.orch/queue/claimed/run-live/"
echo "$HOLDER" >"$L/.orch/queue/claimed/run-live/${jf##*/}.4.pid"
rm -f "$L/.orch/queue/holder.pid"
sleep 2.5
assert_eq "$(kinds a-l4 'still queued')" "" "claimed with a live worker: no error"
rm -rf "$L/.orch/queue/claimed"

echo "# waiter: a second tick between two clock reads, live holder → no error"
# Fake clock that advances one second on every read.
mkdir -p "$TMP/clock"
cat >"$TMP/clock/date" <<EOF
#!/usr/bin/env bash
[ "\$*" = +%s ] || exec "$(command -v date)" "\$@"
n=\$(( \$(cat "$TMP/clock/n" 2>/dev/null || echo 0) + 1 ))
echo "\$n" | tee "$TMP/clock/n"
EOF
chmod +x "$TMP/clock/date"
echo "$HOLDER" >"$L/.orch/queue/holder.pid"
PATH="$TMP/clock:$PATH" ORCH_QUEUE_WAIT_SECS=1 launch a-l6 --repo "$L" --mode ready-pickup --issue 6
wait_for '[ "$(cat "$TMP/clock/n" 2>/dev/null || echo 0)" -ge 6 ]' 20 || fail "waiter did not read the clock"
assert_eq "$(kinds a-l6 'still queued')" "" "clock tick with a live holder: no error"
rm -f "$L"/.orch/queue/*.json "$L/.orch/queue/holder.pid"
release_lock

echo "# mkdir lock (no flock on PATH): enqueue, wait, drain once"
NOFLOCK="$(orch_test_path_without "$TMP/nf" flock)"
sleep 30 &
SLEEPER=$!
mkdir -p "$LOCK.d"
echo "$SLEEPER" >"$LOCK.d/pid"
echo mk-run >"$LOCK.d/run"
: >"$FAKE_LOG"
FAKE_RUN=mk-run PATH="$NOFLOCK" launch a-l5 --repo "$L" --mode ready-pickup --issue 5
assert_eq "$rc" "0" "mkdir lock: queued"
assert_contains "$out" "queued for run mk-run" "mkdir lock: names the run"
sleep 0.6
assert_eq "$(wc -l <"$FAKE_LOG" | tr -d ' ')" "1" "mkdir lock: no drain while the owner lives"
kill "$SLEEPER" 2>/dev/null || true
wait "$SLEEPER" 2>/dev/null || true
SLEEPER=""
wait_for '[ "$(jobs_left "$L")" = 0 ]' 20 || fail "mkdir lock: waiter did not drain after the owner died"
assert_eq "$(grep -c -- '--mode drain' "$FAKE_LOG")" "1" "mkdir lock: one drain run"
rm -rf "$LOCK.d"
unset ORCH_LOCK_RETRY_BIN FAKE_LOG FAKE_REPO FAKE_RUN

###############################################################################
echo "# real orch.sh holders"
R="$TMP/repo"
mkdir -p "$R/foam/plans"
git -C "$R" init -q -b main
git -C "$R" config user.email t@t
git -C "$R" config user.name t
for n in 1 2 3 4 5 6 7 9; do printf '# PLAN-%s\n' "$n" >"$R/foam/plans/PLAN-$n-q.md"; done
git -C "$R" add foam
git -C "$R" commit -qm init
GATE="$TMP/gate1" GATE77="$TMP/gate77"
# PRs are merged (done, no review/CI) except feat/1 before GATE and feat/9 (never).
cat >"$STUB/gh" <<EOF
#!/usr/bin/env bash
case "\$*" in
  *"pr list"*feat/9-issue-9*) echo '[]' ;;
  *"pr list"*feat/1-issue-1*) [ -f "$GATE" ] && echo '[{"number":201,"url":"https://example/pull/201","state":"MERGED","title":"x"}]' || echo '[]' ;;
  *"pr list"*) echo '[{"number":202,"url":"https://example/pull/202","state":"MERGED","title":"x"}]' ;;
  *"pr view"*headRefName*) echo feat/x ;;
  *"pr view"*isCrossRepository*) echo false ;;
  *"repo view"*defaultBranchRef*) echo main ;;
  *"repo view"*) echo stub/repo ;;
  *"pr view"*reviews*) echo '{"commits":[{"committedDate":"2026-11-10T10:00:00Z"}],"reviews":[{"author":{"login":"o"},"authorAssociation":"OWNER","state":"CHANGES_REQUESTED","submittedAt":"2026-11-10T11:00:00Z","body":"FIX"}],"comments":[]}' ;;
  *"api graphql"*) echo '{"data":{"repository":{"pullRequest":{"reviewThreads":{"nodes":[]}}}}}' ;;
  *"pr checks"*) echo '[{"name":"ci","state":"SUCCESS","bucket":"pass"}]' ;;
  *"pr view"*mergeable*) echo '{"mergeable":"MERGEABLE","state":"OPEN"}' ;;
  *"pr view"*title*) echo t ;;
  *"issue view"*) echo Test ;;
  *) exit 0 ;;
esac
EOF
cat >"$STUB/stub-agent" <<EOF
#!/usr/bin/env bash
prompt="\$(cat)"
case "\$prompt" in
  *"Reviewer prompt"*)
    echo approved >"\$(printf '%s\n' "\$prompt" | grep '^Verdict file: ' | head -n 1 | cut -d' ' -f3-)"
    exit 0 ;;
esac
case "\$PWD" in
  *pr-77-fix*) touch "$TMP/agent77"; while [ ! -f "$GATE77" ]; do sleep 0.1; done ;;
esac
case "\$prompt" in
  *'Child issue: \`#1\`'*) touch "$TMP/agent1"; while [ ! -f "$GATE" ]; do sleep 0.1; done ;;
  *'Child issue: \`#9\`'*) exit 1 ;;
esac
exit 0
EOF
chmod +x "$STUB/gh" "$STUB/stub-agent"
export PATH="$STUB:$PATH"
export ORCH_AGENT="$STUB/stub-agent" ORCH_TMUX=0 ORCH_PROGRESS=0 ORCH_FRONTIER=0 ORCH_GRAPH=1
export ORCH_VERIFY=true ORCH_ALLOW_NO_CHECKS=1 ORCH_GRAPH_VERIFY=0

echo "# ready-pickup holder drains jobs between slots; lines go to the requester (1a)"
set -m
CDAMUX_AGENT_ID=a-holder ORCH_RUN_ID=hold-1 bash "$SCRIPTS/orch.sh" --repo "$R" --mode ready-pickup \
  --issue 1 --agent "$STUB/stub-agent" --max-parallel 3 >"$TMP/hold1.log" 2>&1 &
RUN_PID=$!
set +m
wait_for '[ -f "$TMP/agent1" ]' 120 || { fail "holder's own worker did not start"; cat "$TMP/hold1.log" >&2; }
launch a-req --repo "$R" --mode ready-pickup --issue 2 --agent "$STUB/stub-agent"
assert_eq "$rc" "0" "real 75 → queued"
assert_contains "$out" "queued for run hold-1" "names the real holding run"
launch a-req --repo "$R" --mode pr-fix --pr 78
launch a-dup --repo "$R" --mode ready-pickup --issue 1
wait_for '[ -n "$(kinds a-req "worker #2 done")" ] && [ -n "$(kinds a-req "worker #pr-78 done")" ]' 120 \
  || fail "queued jobs did not finish while the holder's worker runs"
assert_eq "$(test -f "$GATE" && echo late || echo between-slots)" "between-slots" "drained while own #1 still runs"
gf="$CDAMUX_HOME/runs/hold-1.json"
assert_eq "$(jq -r .status "$gf")" "running" "queued pr-fix did not finish the holder's run"
assert_eq "$(jq -r .parent "$gf")" "a-holder" "holder's run JSON parent unchanged"
assert_eq "$(jq -r '[.nodes[].id] | index("worker-1") != null' "$gf")" "true" "holder's graph nodes survive"
touch "$GATE"
rc=0
wait "$RUN_PID" || rc=$?
RUN_PID=""
assert_eq "$rc" "0" "holder exits 0" || cat "$TMP/hold1.log" >&2
assert_eq "$(kinds a-req 'finished in run hold-1')" "report,report" "one job-end report per job"
assert_eq "$(kinds a-dup '#1 not queued: already in run hold-1')" "report" "duplicate issue: one report, no worker"
assert_eq "$(kinds a-holder 'worker #1 done')" "done" "holder's parent gets its own worker"
assert_eq "$(kinds a-holder 'run hold-1 finished: ok')" "report" "holder's run-end line still sent"
assert_eq "$(inbox a-holder | grep -c -e '#2' -e 'pr-78' || true)" "0" "holder's parent gets no queued line"
assert_eq "$(jq -r .parent "$gf")/$(jq -r .status "$gf")" "a-holder/ok" "run JSON parent + status at the end"
assert_eq "$(jobs_left "$R")" "0" "no job file left"
assert_eq "$(test -d "$R/.orch/worktrees/2-issue-2" && echo kept || echo removed)" "removed" "queued worktree removed on success"
assert_eq "$(grep -c 'summary #' "$TMP/hold1.log")" "3" "summary lines for #1, #2 and pr-78"
wait_for '! pgrep -f -- "--drain .* --repo $R" >/dev/null' 20 || fail "launcher waiters did not exit"

echo "# --mode drain: leftovers first, a dead run's claim requeued; no parent of its own"
export ORCH_REPO="$R"
orch_queue_enqueue ready-pickup "" a-dr '{}' 3 >/dev/null
unset ORCH_REPO
KJ=20261211T000005Z-0000c1a1
mkjob "$R/.orch/queue/claimed/dead-run/$KJ.json" "$KJ" ready-pickup '["4"]' "" a-dr
echo "$dead" >"$R/.orch/queue/claimed/dead-run/$KJ.json.4.pid"
rc=0
CDAMUX_AGENT_ID=a-orch ORCH_RUN_ID=drain-1 bash "$SCRIPTS/orch.sh" --repo "$R" --mode drain \
  --agent "$STUB/stub-agent" >"$TMP/drain.log" 2>&1 || rc=$?
assert_eq "$rc" "0" "drain run exits 0" || cat "$TMP/drain.log" >&2
assert_eq "$(kinds a-dr 'worker #3 done'),$(kinds a-dr 'worker #4 done')" "done,done" "both jobs ran, lines to the requester"
assert_eq "$(kinds a-dr 'finished in run drain-1')" "report,report" "job-end per job"
assert_eq "$(inbox a-orch)" "" "no heartbeat or run-end line for the caller"
assert_eq "$(jq -r .parent "$CDAMUX_HOME/runs/drain-1.json")" "null" "drain run JSON parent is null"
assert_eq "$(jq -r .status "$CDAMUX_HOME/runs/drain-1.json")" "ok" "drain run ends ok"
assert_eq "$(jobs_left "$R")" "0" "queue empty"

echo "# --max-parallel 1 + --fail-fast: a failing queued job does not stop own issues"
export ORCH_REPO="$R"
orch_queue_enqueue ready-pickup "" a-ff '{"ORCH_MAX_ITER":"1"}' 9 >/dev/null
unset ORCH_REPO
rc=0
CDAMUX_AGENT_ID=a-h3 ORCH_RUN_ID=hold-3 bash "$SCRIPTS/orch.sh" --repo "$R" --mode ready-pickup \
  --issue 5 --issue 6 --max-parallel 1 --fail-fast --agent "$STUB/stub-agent" >"$TMP/hold3.log" 2>&1 || rc=$?
assert_eq "$rc" "0" "holder exits 0" || cat "$TMP/hold3.log" >&2
assert_eq "$(jq -r .status "$CDAMUX_HOME/runs/hold-3.json")" "ok" "holder run status ok"
assert_eq "$(kinds a-h3 'worker #5 done'),$(kinds a-h3 'worker #6 done')" "done,done" "own issues all ran"
assert_eq "$(kinds a-ff 'worker #9')" "error" "requester gets the queued job's error"
assert_eq "$(kinds a-h3 'worker #9')" "" "holder's parent does not"

echo "# pr-fix holder: a queued job runs while its own PR is still running"
set -m
CDAMUX_AGENT_ID=a-h4 ORCH_RUN_ID=prfix-hold bash "$SCRIPTS/orch.sh" --repo "$R" --mode pr-fix --pr 77 \
  --agent "$STUB/stub-agent" >"$TMP/hold4.log" 2>&1 &
RUN_PID=$!
set +m
wait_for '[ -f "$TMP/agent77" ]' 120 || { fail "own PR agent did not start"; cat "$TMP/hold4.log" >&2; }
export ORCH_REPO="$R"
orch_queue_enqueue ready-pickup "" a-r4 '{}' 7 >/dev/null
unset ORCH_REPO
wait_for '[ -n "$(kinds a-r4 "worker #7 done")" ]' 120 || fail "queued job did not run during the own PR"
assert_eq "$(test -f "$GATE77" && echo late || echo during)" "during" "queued job ran while the own PR waits"
touch "$GATE77"
rc=0
wait "$RUN_PID" || rc=$?
RUN_PID=""
assert_eq "$rc" "0" "pr-fix holder exits 0" || cat "$TMP/hold4.log" >&2
assert_eq "$(kinds a-h4 'worker #pr-77 done')" "done" "own PR terminal line to the holder's parent"
assert_eq "$(kinds a-h4 'run prfix-hold finished: ok')" "report" "pr-fix run-end line"
assert_eq "$(kinds a-r4 'finished in run prfix-hold')" "report" "job-end to the requester"

summary
