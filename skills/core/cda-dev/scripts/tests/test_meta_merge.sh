#!/usr/bin/env bash
# ADR-016 allowlist predicate + harness merge stub (#406).
set -euo pipefail
TROOT="$(cd "$(dirname "$0")" && pwd)"
SCRIPTS="$(cd "$TROOT/.." && pwd)"
# shellcheck source=helpers.sh
source "$TROOT/helpers.sh"
# shellcheck source=../lib/meta.sh
source "$TROOT/../lib/meta.sh"
# shellcheck source=../lib/worktree.sh
source "$TROOT/../lib/worktree.sh"
source "$TROOT/../lib/lock.sh"
source "$TROOT/../lib/verify.sh"
source "$TROOT/../lib/ci.sh"

TMP="$(cd "$(mktemp -d)" && pwd -P)"
ORIGIN="$(mktemp -d)"
_ORIG_PATH="$PATH"
STUB_BIN="$(mktemp -d)"
MERGE_LOG="$STUB_BIN/merge.log"

cleanup() {
  PATH="$_ORIG_PATH"
  rm -rf "$TMP/.orch/worktrees" 2>/dev/null || true
  git -C "$TMP" worktree prune 2>/dev/null || true
  rm -rf "$TMP" "$STUB_BIN" "$ORIGIN"
}
trap cleanup EXIT

paths_rc() {
  set +e
  printf '%s\n' "$@" | orch_meta_paths_allowlisted
  local rc=$?
  set -e
  printf '%s\n' "$rc"
}

echo "# path lists: allow"
assert_eq "$(paths_rc \
  'prd/PRD-403.md' \
  'plans/PLAN-406.md' \
  'foam/decisions/ADR-016-foam-first-kanban.md' \
  'foam/board/406-worker-meta-automerge.md' \
  'foam/index.md' \
  'foam/architecture/notes.md')" "0" \
  "prd+plans+decisions+board+moc allowlisted"

echo "# path lists: reject"
assert_eq "$(paths_rc 'doc/orchestration.md')" "1" "doc/ rejected"
assert_eq "$(paths_rc 'README.md')" "1" "README rejected"
assert_eq "$(paths_rc 'skills/core/cda-dev/SKILL.md')" "1" "skills/ rejected"
assert_eq "$(paths_rc 'foam/features/shipped.md')" "1" "shipped catalog rejected"
assert_eq "$(paths_rc 'foam/features/backlog.md')" "1" "backlog catalog rejected"
assert_eq "$(paths_rc 'foam/features/out-of-scope.md')" "1" "out-of-scope catalog rejected"
assert_eq "$(paths_rc 'foam/features/index.md')" "1" "features index catalog rejected"
assert_eq "$(paths_rc 'foam/out-of-scope.md')" "1" "out-of-scope register rejected"
assert_eq "$(paths_rc 'prd/x.md' 'skills/x.sh')" "1" "mixed list fail-closed"
assert_eq "$(paths_rc)" "1" "empty list fail-closed"
assert_eq "$(paths_rc 'cdamux/crates/cdamux-cli/src/main.rs')" "1" "cdamux crate rejected"
assert_eq "$(paths_rc 'install.sh')" "1" "install.sh rejected"

echo "# git diff merge-base…HEAD (feature branch vs main)"
git -C "$TMP" init -q
git -C "$TMP" config user.email test@test
git -C "$TMP" config user.name test
echo init >"$TMP/README"
git -C "$TMP" add README
git -C "$TMP" commit -qm init
git -C "$TMP" branch -M main
# Bare origin: the merge path fetches origin/<default> and checks freshness (Q4).
git init -q --bare -b main "$ORIGIN"
git -C "$TMP" remote add origin "$ORIGIN"
git -C "$TMP" push -q origin main
export ORCH_REPO="$TMP" ORCH_MERGEABLE_WAIT=0
git -C "$TMP" checkout -q -b feat-allow
mkdir -p "$TMP/prd" "$TMP/plans" "$TMP/foam/board" "$TMP/foam/decisions"
printf 'meta\n' >"$TMP/prd/x.md"
printf 'plan\n' >"$TMP/plans/y.md"
printf 'adr\n' >"$TMP/foam/decisions/z.md"
printf 'card\n' >"$TMP/foam/board/c.md"
git -C "$TMP" add prd plans foam
git -C "$TMP" commit -qm "allowlisted"
if orch_meta_diff_allowlisted "$TMP"; then
  PASSES=$((PASSES + 1))
else
  FAILS=$((FAILS + 1))
  printf 'FAIL allowlisted commit should pass predicate\n' >&2
fi

mkdir -p "$TMP/skills"
printf 'nope\n' >"$TMP/skills/x.sh"
git -C "$TMP" add skills/x.sh
git -C "$TMP" commit -qm "skills"
if orch_meta_diff_allowlisted "$TMP"; then
  FAILS=$((FAILS + 1))
  printf 'FAIL skills path must fail-closed\n' >&2
else
  PASSES=$((PASSES + 1))
fi

git -C "$TMP" reset --hard HEAD~1 >/dev/null

echo "# rename: old path outside allowlist still fail-closed"
git -C "$TMP" checkout -q main
mkdir -p "$TMP/skills"
printf 'old\n' >"$TMP/skills/old.sh"
git -C "$TMP" add skills/old.sh
git -C "$TMP" commit -qm "skills on main"
git -C "$TMP" push -q origin main
git -C "$TMP" checkout -q -b feat-rename
mkdir -p "$TMP/prd"
git -C "$TMP" mv skills/old.sh prd/new.md
git -C "$TMP" commit -qm "rename into prd"
if orch_meta_diff_allowlisted "$TMP"; then
  FAILS=$((FAILS + 1))
  printf 'FAIL rename from skills/ to prd/ must fail-closed\n' >&2
else
  PASSES=$((PASSES + 1))
fi
# Put origin/main back where feat-allow branched, so it is not behind below.
git -C "$TMP" push -q --force origin main~1:main
git -C "$TMP" checkout -q feat-allow

echo "# harness stub: merge invoked only on allow"
: >"$MERGE_LOG"
cat >"$STUB_BIN/gh" <<EOF
#!/usr/bin/env bash
echo "\$*" >>"$MERGE_LOG"
case "\$*" in
  *"pr diff"*)
    printf '%s\n' "\${GH_STUB_PR_FILES:-}"
    exit 0
    ;;
  *rebaseMergeAllowed*) echo "\${GH_STUB_REBASE:-true}" ;;
  *headRefName*) echo "\${GH_STUB_HEAD:-feat-allow}" ;;
  *"pr view"*) echo "{\"mergeable\":\"\${GH_STUB_MERGEABLE:-MERGEABLE}\",\"state\":\"OPEN\"}" ;;
  *"pr merge"*)
    [ -z "\${GH_STUB_MERGE_FAIL:-}" ] || { echo "\$GH_STUB_MERGE_FAIL" >&2; exit 1; }
    exit 0
    ;;
  *)
    exit 0
    ;;
esac
EOF
chmod +x "$STUB_BIN/gh"
export PATH="$STUB_BIN:$PATH"

ALLOW_PR_FILES=$'prd/x.md\nplans/y.md\nfoam/decisions/z.md\nfoam/board/c.md'
set +e
GH_STUB_PR_FILES="$ALLOW_PR_FILES" orch_meta_try_merge 42 "$TMP" >/dev/null 2>"$STUB_BIN/allow.err"
rc_allow=$?
set -e
assert_eq "$rc_allow" "0" "try_merge succeeds on allowlist diff"
assert_contains "$(cat "$MERGE_LOG")" "pr merge 42" "gh pr merge invoked on allow"
assert_contains "$(cat "$MERGE_LOG")" "match-head-commit $(git -C "$TMP" rev-parse HEAD)" "merge pins worktree HEAD"
assert_contains "$(cat "$MERGE_LOG")" "pr merge 42 --rebase" "merge method is rebase only (Q5)"

echo "# repo without rebase merges: clear error, no merge, no fallback (Q26)"
: >"$MERGE_LOG"
set +e
GH_STUB_REBASE=false GH_STUB_PR_FILES="$ALLOW_PR_FILES" orch_meta_try_merge 45 "$TMP" >/dev/null 2>"$STUB_BIN/norebase.err"
rc_nr=$?
set -e
assert_eq "$rc_nr" "2" "rebase disallowed = merge failure (rc 2), not a skip"
assert_contains "$(cat "$STUB_BIN/norebase.err")" "does not allow rebase merges" "clear rebase-disallowed reason"
if grep -q "pr merge" "$MERGE_LOG"; then
  FAILS=$((FAILS + 1)); printf 'FAIL no merge attempt (no fallback method) when rebase is disallowed\n' >&2
else
  PASSES=$((PASSES + 1))
fi

echo "# mergeable=UNKNOWN is refused (Q4)"
: >"$MERGE_LOG"
set +e
GH_STUB_MERGEABLE=UNKNOWN GH_STUB_PR_FILES="$ALLOW_PR_FILES" orch_meta_try_merge 46 "$TMP" >/dev/null 2>"$STUB_BIN/unk.err"
rc_unk=$?
set -e
assert_eq "$rc_unk" "2" "UNKNOWN mergeable refuses the merge"
assert_contains "$(cat "$STUB_BIN/unk.err")" "mergeable=UNKNOWN" "UNKNOWN reason logged"
if grep -q "pr merge" "$MERGE_LOG"; then
  FAILS=$((FAILS + 1)); printf 'FAIL no merge on UNKNOWN\n' >&2
else
  PASSES=$((PASSES + 1))
fi

echo "# gh pr merge failure is rc 2 with the gh error (H1)"
set +e
GH_STUB_MERGE_FAIL="X required" GH_STUB_PR_FILES="$ALLOW_PR_FILES" orch_meta_try_merge 47 "$TMP" >/dev/null 2>"$STUB_BIN/mfail.err"
rc_mf=$?
set -e
assert_eq "$rc_mf" "2" "gh pr merge failure is rc 2"
assert_contains "$ORCH_MERGE_ERROR" "X required" "gh error carried in ORCH_MERGE_ERROR"

echo "# local allowlist + stub PR files with skills/ must not merge"
: >"$MERGE_LOG"
set +e
GH_STUB_PR_FILES=$'prd/x.md\nskills/from-worker.sh' \
  orch_meta_try_merge 44 "$TMP" >/dev/null 2>"$STUB_BIN/prdirty.err"
rc_prdirty=$?
set -e
assert_eq "$rc_prdirty" "1" "try_merge skips when GitHub PR files include skills/"
if grep -q "pr merge" "$MERGE_LOG"; then
  FAILS=$((FAILS + 1))
  printf 'FAIL gh pr merge must not run when PR files include skills/\n%s\n' "$(cat "$MERGE_LOG")" >&2
else
  PASSES=$((PASSES + 1))
fi
assert_contains "$(cat "$STUB_BIN/prdirty.err")" "PR diff outside ADR-016 allowlist" "PR-files skip reason logged"

: >"$MERGE_LOG"
mkdir -p "$TMP/doc"
printf 'docs\n' >"$TMP/doc/x.md"
git -C "$TMP" add doc/x.md
git -C "$TMP" commit -qm "doc"
set +e
GH_STUB_PR_FILES="$ALLOW_PR_FILES" orch_meta_try_merge 43 "$TMP" >/dev/null 2>"$STUB_BIN/reject.err"
rc_reject=$?
set -e
assert_eq "$rc_reject" "1" "try_merge skips mixed/doc worktree diff"
if grep -q "pr merge" "$MERGE_LOG"; then
  FAILS=$((FAILS + 1))
  printf 'FAIL gh pr merge must not run on reject\n' >&2
else
  PASSES=$((PASSES + 1))
fi
assert_contains "$(cat "$STUB_BIN/reject.err")" "outside ADR-016 allowlist" "skip reason logged"

summary
