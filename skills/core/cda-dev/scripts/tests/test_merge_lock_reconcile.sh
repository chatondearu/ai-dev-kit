#!/usr/bin/env bash
# merge-lock.sh `merge` calls orch_board_reconcile once, after the lock is released.
# A refused merge, a held lock, and `-- CMD` do not. A failing reconcile stays exit 0.
set -euo pipefail
TROOT="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=helpers.sh
source "$TROOT/helpers.sh"

TMP="$(cd "$(mktemp -d)" && pwd -P)"
_ORIG_PATH="$PATH"
holder=""
cleanup() {
  PATH="$_ORIG_PATH"
  [ -z "$holder" ] || kill -9 "$holder" 2>/dev/null || true
  wait "$holder" 2>/dev/null || true
  rm -rf "$TMP"
}
trap cleanup EXIT

export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
export ORCH_MERGEABLE_WAIT=0 ORCH_MERGE_LOCK_WAIT=3 ORCH_PROGRESS=0
ORIGIN="$TMP/origin.git"
R="$TMP/repo"
STUB="$TMP/stub"
LOG="$TMP/reconcile.log"
mkdir -p "$STUB" "$R/foam/board"
: >"$LOG"

git init -q --bare -b main "$ORIGIN"
git init -q -b main "$R"
echo card >"$R/foam/board/1.md"
echo init >"$R/README"
git -C "$R" add README foam/board/1.md
git -C "$R" commit -qm init
git -C "$R" remote add origin "$ORIGIN"
git -C "$R" push -q origin main

git -C "$R" checkout -q -b feat/behind
echo old >"$R/old.txt"
git -C "$R" add old.txt
git -C "$R" commit -qm old
git -C "$R" push -q origin feat/behind
git -C "$R" checkout -q main
echo newer >"$R/newer.txt"
git -C "$R" add newer.txt
git -C "$R" commit -qm newer
git -C "$R" push -q origin main
git -C "$R" checkout -q -b feat/m
echo m >"$R/m.txt"
git -C "$R" add m.txt
git -C "$R" commit -qm m
git -C "$R" push -q origin feat/m

echo feat/m >"$STUB/pr-1"
echo feat/behind >"$STUB/pr-2"

cat >"$STUB/gh" <<EOF
#!/usr/bin/env bash
case "\$*" in
  *rebaseMergeAllowed*) echo true ;;
  *"pr view"*baseRefName*) echo main ;;
  *"pr view"*headRefName*) cat "$STUB/pr-\$3" ;;
  *"pr view"*) echo '{"mergeable":"MERGEABLE","state":"OPEN"}' ;;
  *"pr merge"*) exit 0 ;;
  *) exit 0 ;;
esac
EOF
chmod +x "$STUB/gh"

# Records the reconcile invocation and whether this process can take the merge lock.
cat >"$STUB/foam-board.sh" <<EOF
#!/usr/bin/env bash
printf '%s\n' "\$*" >>"$LOG"
# perl flock(2): stock macOS has no flock(1).
if perl -MFcntl=:flock -e 'open(my \$f, ">>", \$ARGV[0]) or die; exit(flock(\$f, LOCK_EX | LOCK_NB) ? 0 : 1)' "$R/.orch/merge.lock"; then
  echo lock-free >>"$LOG"
else
  echo lock-held >>"$LOG"
fi
exit "\${STUB_RECONCILE_RC:-0}"
EOF
chmod +x "$STUB/foam-board.sh"
export PATH="$STUB:$PATH" ORCH_FOAM_BOARD="$STUB/foam-board.sh"

run_merge() { # pr
  : >"$LOG"
  set +e
  out="$(cd /tmp && bash "$TROOT/../merge-lock.sh" --repo "$R" merge "$1" 2>&1)"
  rc=$?
  set -e
}

echo "# help names the post-merge reconcile"
assert_contains "$(bash "$TROOT/../merge-lock.sh" --help)" "orch_board_reconcile" "help names orch_board_reconcile"

echo "# successful merge: reconcile once, lock already released"
run_merge 1
assert_eq "$rc" "0" "fresh PR merged"
assert_eq "$(cat "$LOG")" "$(printf '%s\n' 'reconcile --pr' 'lock-free')" "reconcile once after the lock is free"

echo "# refused merge (behind the base): no reconcile, exit 1"
run_merge 2
assert_eq "$rc" "1" "behind PR refused"
assert_contains "$out" "behind origin/main" "behind reason"
assert_eq "$(cat "$LOG")" "" "refused merge does not reconcile"

echo "# merge-lock.sh -- CMD does not reconcile"
: >"$LOG"
set +e
out="$(cd /tmp && bash "$TROOT/../merge-lock.sh" --repo "$R" -- sh -c 'exit 7' 2>&1)"
rc=$?
set -e
assert_eq "$rc" "7" "command status is kept"
assert_eq "$(cat "$LOG")" "" "-- CMD does not reconcile"

echo "# exit 75 (lock still held) does not reconcile"
perl -MFcntl=:flock -e 'open(my $f, ">>", $ARGV[0]) or die; flock($f, LOCK_EX) or die; print "held\n"; $| = 1; sleep 30' \
  "$R/.orch/merge.lock" >"$TMP/held" &
holder=$!
until [ -s "$TMP/held" ]; do sleep 0.1; done
rm -f "$TMP/held"
: >"$LOG"
set +e
ORCH_MERGE_LOCK_WAIT=1 out="$(cd /tmp && bash "$TROOT/../merge-lock.sh" --repo "$R" merge 1 2>&1)"
rc=$?
set -e
assert_eq "$rc" "75" "held lock exits 75"
assert_contains "$out" "still held" "held-lock reason"
assert_eq "$(cat "$LOG")" "" "held lock does not reconcile"
kill -9 "$holder" 2>/dev/null || true
wait "$holder" 2>/dev/null || true
holder=""

echo "# reconcile command exits non-zero: merge still exits 0"
export STUB_RECONCILE_RC=1
run_merge 1
unset STUB_RECONCILE_RC
assert_eq "$rc" "0" "failing reconcile does not fail the merge"
assert_contains "$out" "board reconcile failed" "failure is a warning"
assert_eq "$(cat "$LOG")" "$(printf '%s\n' 'reconcile --pr' 'lock-free')" "failing reconcile still ran once after release"

echo "# ORCH_BOARD_RECONCILE=0 does not run a reconcile"
export ORCH_BOARD_RECONCILE=0
run_merge 1
unset ORCH_BOARD_RECONCILE
assert_eq "$rc" "0" "merge succeeds with reconcile off"
assert_eq "$(cat "$LOG")" "" "ORCH_BOARD_RECONCILE=0 skips reconcile"

echo "# repo without foam/board does not run a reconcile"
rm -rf "$R/foam/board"
run_merge 1
assert_eq "$rc" "0" "merge succeeds without a board"
assert_eq "$(cat "$LOG")" "" "no foam/board skips reconcile"
mkdir -p "$R/foam/board"

# The script defines orch_board_reconcile itself. BASH_ENV replaces that
# function once it exists, so a return of 1 is the caller's problem.
# posix skips BASH_ENV (SHELLOPTS or POSIXLY_CORRECT). Force SHELLOPTS, then
# drop both for the child (SHELLOPTS is readonly; only `env -u` clears it).
echo "# helper returns non-zero: merge still exits 0"
cat >"$TMP/force-fail.bash" <<EOF
trap '
  if declare -F orch_board_reconcile >/dev/null; then
    orch_board_reconcile() { echo forced-fail >>"$LOG"; return 1; }
    trap - DEBUG
  fi
' DEBUG
EOF
export BASH_ENV="$TMP/force-fail.bash"
# Under orch the env exports orch_* functions (BASH_FUNC_*): an inherited
# orch_board_reconcile would fire the trap before meta.sh redefines it.
unset -f orch_board_reconcile
: >"$LOG"
set +e
out="$(cd /tmp && env -u POSIXLY_CORRECT \
  SHELLOPTS=posix:braceexpand:hashall:interactive-comments \
  bash -c 'exec env -u SHELLOPTS -u POSIXLY_CORRECT bash "$@"' _ \
  "$TROOT/../merge-lock.sh" --repo "$R" merge 1 2>&1)"
rc=$?
set -e
unset BASH_ENV
assert_eq "$rc" "0" "non-zero helper does not fail the merge"
assert_eq "$(cat "$LOG")" "forced-fail" "the stand-in helper ran once"

summary
