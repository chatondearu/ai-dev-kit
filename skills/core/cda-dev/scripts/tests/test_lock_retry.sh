#!/usr/bin/env bash
# Launcher seam (ADR-020 §4), #462 fallback: when the job cannot be queued
# (PLAN-549; here the queue dir is unwritable), on exit 75 report the holding run and
# do not start the retry until the flock can be taken; a second 75 does not start a
# third. The queue path itself: test_lock_queue.sh.
set -euo pipefail
TROOT="$(cd "$(dirname "$0")" && pwd)"
SCRIPTS="$(cd "$TROOT/.." && pwd)"
# shellcheck source=helpers.sh
source "$TROOT/helpers.sh"

if ! command -v flock >/dev/null 2>&1; then
  echo "skip: flock not installed"
  exit 0
fi
if ! command -v jq >/dev/null 2>&1; then
  echo "skip: jq not installed"
  exit 0
fi

TMP="$(mktemp -d)"
cleanup() {
  [ -z "${HOLDER:-}" ] || kill "$HOLDER" 2>/dev/null || true
  [ -z "${LAUNCH:-}" ] || kill "$LAUNCH" 2>/dev/null || true
  rm -rf "$TMP"
}
trap cleanup EXIT

REPO="$TMP/repo"
mkdir -p "$REPO/.orch"
LOCK="$REPO/.orch/orch.lock"
COUNT="$TMP/count"
echo 0 >"$COUNT"
CODE="$TMP/code"
echo 0 >"$CODE"
RUN_ID="20261203T160629Z"

cat >"$TMP/fake-orch" <<'EOF'
#!/usr/bin/env bash
n=$(( $(cat "$FAKE_ORCH_COUNT") + 1 ))
printf '%s\n' "$n" >"$FAKE_ORCH_COUNT"
code="$(cat "$FAKE_ORCH_CODE")"
if [ "$code" = 75 ]; then
  printf 'orch: lock held by run %s (%s)\n' "$FAKE_ORCH_RUN" "$FAKE_ORCH_LOCK" >&2
fi
exit "$code"
EOF
chmod +x "$TMP/fake-orch"

export CDAMUX_HOME="$TMP/cdamux" CDAMUX_AGENT_ID="a-parent462"
export ORCH_LOCK_RETRY_BIN="$TMP/fake-orch"
export FAKE_ORCH_COUNT="$COUNT" FAKE_ORCH_CODE="$CODE"
export FAKE_ORCH_RUN="$RUN_ID" FAKE_ORCH_LOCK="$LOCK"
orch_test_stub_cdamux "$TMP"
INBOX="$CDAMUX_HOME/inbox/a-parent462.jsonl"

echo "# exit 0 does not retry and does not report"
bash "$SCRIPTS/orch-lock-retry.sh" --repo "$REPO" --mode ready-pickup --issue 1 \
  >"$TMP/ok.out" 2>"$TMP/ok.err"
assert_eq "$(cat "$COUNT")" "1" "a clean orch.sh runs once"
assert_eq "$(test -e "$INBOX" && echo yes || echo no)" "no" "no parent report on success"

echo "# held flock, unwritable queue: report the run id, do not start the retry"
: >"$REPO/.orch/queue" # a file: mkdir of the queue dir fails, enqueue fails
echo 75 >"$CODE"
echo 0 >"$COUNT"
# A different id on disk: the report must come from orch's stderr line.
printf 'other-run\n' >"$LOCK.run"
bash -c 'exec 8>"$1"; flock 8; touch "$2"; while [ ! -f "$3" ]; do sleep 0.05; done' \
  _ "$LOCK" "$TMP/held" "$TMP/release" &
HOLDER=$!
for _ in $(seq 1 50); do
  [ -f "$TMP/held" ] && ! flock -n "$LOCK" -c true && break
  sleep 0.05
done
[ -f "$TMP/held" ] || { echo "FAIL holder did not start" >&2; exit 1; }
if flock -n "$LOCK" -c true; then
  echo "FAIL flock was not held" >&2
  exit 1
fi

bash "$SCRIPTS/orch-lock-retry.sh" --repo "$REPO" --mode ready-pickup --issue 1 \
  >"$TMP/retry.out" 2>"$TMP/retry.err" &
LAUNCH=$!
for _ in $(seq 1 50); do
  [ -f "$INBOX" ] && grep -q "lock held by run $RUN_ID" "$INBOX" && break
  sleep 0.05
done
assert_file "$INBOX" "parent inbox written while the flock is held"
assert_contains "$(cat "$INBOX")" "lock held by run $RUN_ID" "report carries the run id from stderr"
assert_eq "$(jq -r .kind <"$INBOX")" "report" "first 75 is kind=report"
assert_eq "$(jq -r .text <"$INBOX")" "orch: lock held by run $RUN_ID ($LOCK)" \
  "report text is the line orch.sh printed"
assert_eq "$(cat "$COUNT")" "1" "retry has not started while the flock is held"
sleep 0.6
assert_eq "$(cat "$COUNT")" "1" "still one orch.sh after several polls"

echo "# release: exactly one orch.sh, and a second 75 stops"
touch "$TMP/release"
wait "$HOLDER" 2>/dev/null || true
HOLDER=""
for _ in $(seq 1 50); do
  [ "$(cat "$COUNT")" = 2 ] && break
  sleep 0.05
done
set +e
wait "$LAUNCH"
rc=$?
set -e
LAUNCH=""
assert_eq "$rc" "75" "launcher exits 75 when the retry is held again"
assert_eq "$(cat "$COUNT")" "2" "exactly one orch.sh started after release"
assert_eq "$(wc -l <"$INBOX" | tr -d ' ')" "2" "second 75 reports and does not start a third run"
assert_eq "$(jq -r .kind <"$INBOX" | sort -u)" "report" "both parent messages are kind=report"
assert_eq "$(grep -c "lock held by run $RUN_ID" "$INBOX")" "2" "both reports name the holding run"

summary
