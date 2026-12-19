#!/usr/bin/env bash
# merge-lock.sh merge auto-rebases a PR that is only BEHIND origin/<default>:
# clean (rebased, verified, pushed with a lease, merged on the new head), conflict
# (refused, temp worktree removed), docs-only (verify skipped), red verify, fork PR.
# Fixture: bare origin + gh stub that serves PR metadata from the bare origin.
set -euo pipefail
TROOT="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=helpers.sh
source "$TROOT/helpers.sh"

TMP="$(cd "$(mktemp -d)" && pwd -P)"
_ORIG_PATH="$PATH"
cleanup() {
  PATH="$_ORIG_PATH"
  git -C "$TMP/repo" worktree prune 2>/dev/null || true
  rm -rf "$TMP"
}
trap cleanup EXIT

export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
ORIGIN="$TMP/origin.git"
R="$TMP/repo"
SIB="$TMP/sibling"
STUB="$TMP/stub"
mkdir -p "$STUB"

git init -q --bare -b develop "$ORIGIN"
git init -q -b develop "$R"
echo init >"$R/README"
git -C "$R" add README
git -C "$R" commit -qm init
git -C "$R" remote add origin "$ORIGIN"
git -C "$R" push -q origin develop
git clone -q "$ORIGIN" "$SIB"

sibling_push() { # file content: a sibling PR lands on origin/develop
  git -C "$SIB" checkout -q develop
  git -C "$SIB" pull -q --rebase origin develop
  mkdir -p "$(dirname "$SIB/$1")"
  printf '%s\n' "$2" >"$SIB/$1"
  git -C "$SIB" add "$1"
  git -C "$SIB" commit -qm "sibling $1"
  git -C "$SIB" push -q origin develop
}
pr_branch() { # pr branch file content: PR <pr> opened from origin/develop
  git -C "$SIB" fetch -q origin develop
  git -C "$SIB" checkout -q -B "$2" origin/develop
  mkdir -p "$(dirname "$SIB/$3")"
  printf '%s\n' "$4" >"$SIB/$3"
  git -C "$SIB" add "$3"
  git -C "$SIB" commit -qm "pr $3"
  git -C "$SIB" push -q origin "$2"
  git -C "$SIB" checkout -q develop
  echo "$2" >"$STUB/pr-$1"
}
remote_head() { git --git-dir="$ORIGIN" rev-parse "refs/heads/$1"; }

cat >"$STUB/gh" <<EOF
#!/usr/bin/env bash
echo "\$*" >>"$STUB/gh.log"
case "\$*" in
  *rebaseMergeAllowed*) echo true ;;
  *"pr checks"*) echo '[{"name":"ci","state":"SUCCESS","bucket":"pass"}]' ;;
  *"pr view"*baseRefName*) echo develop ;;
  *"pr view"*headRefName*) cat "$STUB/pr-\$3" ;;
  *"pr view"*headRefOid*) git --git-dir="$ORIGIN" rev-parse "refs/heads/\$(cat "$STUB/pr-\$3")" ;;
  *"pr view"*isCrossRepository*) [ -e "$STUB/fork" ] && echo true || echo false ;;
  *"pr view"*) echo '{"mergeable":"MERGEABLE","state":"OPEN"}' ;;
  *"pr merge"*) ;;
  *) exit 0 ;;
esac
EOF
chmod +x "$STUB/gh"
export PATH="$STUB:$PATH" ORCH_MERGEABLE_WAIT=0 ORCH_MERGE_REBASE_WAIT=3 ORCH_PROGRESS=0

run_merge() { # pr → rc in $rc, combined output in $out
  : >"$STUB/gh.log"
  set +e
  out="$(bash "$TROOT/../merge-lock.sh" --repo "$R" merge "$1" 2>&1)"
  rc=$?
  set -e
}
assert_no_temp_worktree() {
  assert_eq "$(git -C "$R" worktree list | wc -l | tr -d ' ')" "1" "$1: no worktree left registered"
  assert_eq "$(find "$R/.orch" -maxdepth 1 -name 'merge-rebase.*' | wc -l | tr -d ' ')" "0" "$1: temp dir removed"
}

echo "# behind + clean: rebased, light verify ran, leased update, merge pinned to the new head"
pr_branch 1 feat/a a.txt a
sibling_push b.txt b
old_a="$(remote_head feat/a)"
export ORCH_MERGE_REBASE_VERIFY="echo ran >>'$TMP/verify.log'; test -f b.txt"
run_merge 1
assert_eq "$rc" "0" "behind-clean merged: $out"
new_a="$(remote_head feat/a)"
[ "$new_a" != "$old_a" ] && PASSES=$((PASSES + 1)) || { FAILS=$((FAILS + 1)); echo "FAIL head not rewritten" >&2; }
git -C "$R" fetch -q origin develop feat/a
git -C "$R" merge-base --is-ancestor origin/develop "$new_a" && PASSES=$((PASSES + 1)) \
  || { FAILS=$((FAILS + 1)); echo "FAIL rebased head lacks origin/develop" >&2; }
assert_eq "$(wc -l <"$TMP/verify.log" | tr -d ' ')" "1" "verify ran once on the rebased tree"
assert_contains "$(cat "$STUB/gh.log")" "pr merge 1 --rebase --match-head-commit $new_a" "merge pinned to the new head"
assert_no_temp_worktree "behind-clean"

echo "# behind + conflict: refused, nothing rewritten, no merge, worktree removed"
pr_branch 2 feat/c c.txt mine
sibling_push c.txt theirs
old_c="$(remote_head feat/c)"
run_merge 2
assert_eq "$rc" "1" "behind-conflict refused"
assert_contains "$out" "behind origin/develop and the rebase conflicts" "conflict reason"
assert_eq "$(remote_head feat/c)" "$old_c" "conflicting head untouched"
grep -q "pr merge" "$STUB/gh.log" && { FAILS=$((FAILS + 1)); echo "FAIL merged a conflicting PR" >&2; } || PASSES=$((PASSES + 1))
assert_no_temp_worktree "behind-conflict"

echo "# behind + docs-only: rebased and merged, verify not run"
pr_branch 3 feat/d doc/d.md d
sibling_push e.txt e
: >"$TMP/verify.log"
export ORCH_MERGE_REBASE_VERIFY="echo ran >>'$TMP/verify.log'"
run_merge 3
assert_eq "$rc" "0" "docs-only merged: $out"
assert_eq "$(wc -c <"$TMP/verify.log" | tr -d ' ')" "0" "docs-only diff skipped verify"
assert_contains "$out" "docs-only diff, verify skipped" "skip announced"
assert_no_temp_worktree "docs-only"

echo "# behind + red verify: refused, head not rewritten"
pr_branch 4 feat/f f.txt f
sibling_push g.txt g
old_f="$(remote_head feat/f)"
export ORCH_MERGE_REBASE_VERIFY=false
run_merge 4
assert_eq "$rc" "1" "red verify refused"
assert_contains "$out" "verify failed after rebase on origin/develop" "verify reason"
assert_eq "$(remote_head feat/f)" "$old_f" "red rebase not published"
grep -q "pr merge" "$STUB/gh.log" && { FAILS=$((FAILS + 1)); echo "FAIL merged a red rebase" >&2; } || PASSES=$((PASSES + 1))
assert_no_temp_worktree "red verify"

echo "# behind + fork PR: refused with a clear message"
touch "$STUB/fork"
run_merge 4
assert_eq "$rc" "1" "fork PR refused"
assert_contains "$out" "comes from a fork" "fork reason"
rm -f "$STUB/fork"

echo "# not behind: merged as before, no rebase"
export ORCH_MERGE_REBASE_VERIFY="echo ran >>'$TMP/verify.log'"
: >"$TMP/verify.log"
pr_branch 5 feat/h h.txt h
run_merge 5
assert_eq "$rc" "0" "fresh PR merged: $out"
assert_eq "$(wc -c <"$TMP/verify.log" | tr -d ' ')" "0" "fresh PR runs no verify"

summary
