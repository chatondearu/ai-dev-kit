#!/usr/bin/env bash
# merge-lock.sh --repo DIR merge PR     merge PR by hand under the merge lock (below)
# merge-lock.sh --repo DIR -- CMD...    run CMD in DIR under the merge lock
# The lock is DIR's .orch/merge.lock, the one orch.sh holds for its own merges (Q4).
# `merge` refuses unless the repo allows rebase merges and mergeable is MERGEABLE, then
# `gh pr merge --rebase --match-head-commit <head>`. A PR head that lacks origin/<base>
# after the fetch is rebased here (temp worktree, light verify, leased push, wait for
# green CI and MERGEABLE on the new head); a conflict, a red verify, red/missing CI or
# no push rights refuse. CI "none" needs ORCH_ALLOW_NO_CHECKS=1 or `orch: allow-no-checks`
# in the repo's AGENTS.md.
# ORCH_MERGE_REBASE_VERIFY=<cmd> overrides the light verify (none|0 = skip; default: the
# repo's verify-slice; docs-only diffs skip it). ORCH_MERGE_REBASE_WAIT=<s> bounds the wait
# for GitHub to see the new head (default 60).
# A successful merge releases the lock, then calls orch_board_reconcile once (ADR-016 §3b).
# Exit: CMD's status / 0 merged, 1 refused, 75 lock still held (ORCH_MERGE_LOCK_WAIT).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")" && pwd)"
source "$ROOT/lib/worktree.sh"
source "$ROOT/lib/lock.sh"
source "$ROOT/lib/ci.sh"
source "$ROOT/lib/verify.sh"
# shellcheck source=lib/meta.sh
source "$ROOT/lib/meta.sh"

REPO="$(pwd)"
MERGE_PR=""
while [ $# -gt 0 ]; do
  case "$1" in
    --repo) REPO="$2"; shift 2 ;;
    merge) MERGE_PR="${2:-}"; shift 2 || shift; break ;;
    --) shift; break ;;
    -h|--help) sed -n '2,15p' "$0"; exit 0 ;;
    *) echo "merge-lock: unknown option $1" >&2; exit 2 ;;
  esac
done
if [ -z "$MERGE_PR" ] && [ $# -eq 0 ]; then
  echo "merge-lock: need 'merge <pr>' or -- CMD" >&2
  exit 2
fi
ORCH_REPO="$(orch_repo_root "$REPO")"
cd "$ORCH_REPO"
# `orch: allow-no-checks` in the checkout's AGENTS.md, like orch.sh.
orch_apply_agents_orch_flags
# gh resolves the repo from DIR, never an inherited GH_REPO.
export GH_REPO=""

refuse() { printf 'merge-lock: PR #%s not merged: %s\n' "$MERGE_PR" "$1" >&2; return 1; }

# True when every path read from stdin is docs (no code to verify); no path → true.
_docs_only_paths() {
  local p
  while IFS= read -r p || [ -n "$p" ]; do
    case "$p" in
      ''|*.md|doc/*|docs/*|foam/*) ;;
      *) return 1 ;;
    esac
  done
}

# Light verify of the rebased tree $1; output to a log, its tail shown on failure.
_rebase_verify() {
  local wt="$1" log="$ORCH_REPO/.orch/merge-rebase-verify.log" cmd="${ORCH_MERGE_REBASE_VERIFY:-}" rc=0
  case "$cmd" in
    none|0) return 0 ;;
    "") orch_run_verify "$wt" slice >"$log" 2>&1 9>&- || rc=$? ;;
    *) (cd "$wt" && "$BASH" -euo pipefail -c "$cmd") >"$log" 2>&1 9>&- || rc=$? ;;
  esac
  [ "$rc" -eq 0 ] || tail -n 20 "$log" >&2
  return "$rc"
}

# Remove the temp worktree (idempotent); also the INT/TERM/EXIT trap body.
REBASE_WT=""
_rebase_cleanup() {
  [ -z "$REBASE_WT" ] && return 0
  git worktree remove --force "$REBASE_WT" 9>&- 2>/dev/null || rm -rf "$REBASE_WT"
  git worktree prune 9>&- 2>/dev/null || true
  REBASE_WT=""
}

# Rebase the PR head on origin/<base> in a temp worktree, publish it with a lease and
# wait for CI on the new head. Sets NEW_OID. The temp worktree is always removed, also
# on INT/TERM/EXIT (the merge lock is a flock: the kernel drops it with the process).
_rebase_publish() {
  local pr="$1" head="$2" base="$3" old="$4" cross rc=0
  cross="$(gh pr view "$pr" --json isCrossRepository -q .isCrossRepository 2>/dev/null 9>&-)" || cross=""
  [ "$cross" != true ] || { refuse "behind origin/$base and the PR comes from a fork: no write access, the author rebases"; return 1; }
  mkdir -p "$ORCH_REPO/.orch"
  REBASE_WT="$(mktemp -d "$ORCH_REPO/.orch/merge-rebase.XXXXXX")" || { REBASE_WT=""; refuse "cannot create a temp worktree"; return 1; }
  trap '_rebase_cleanup' EXIT
  trap '_rebase_cleanup; exit 130' INT
  trap '_rebase_cleanup; exit 143' TERM
  printf 'merge-lock: PR #%s is behind origin/%s; rebasing in %s\n' "$pr" "$base" "$REBASE_WT" >&2
  _rebase_publish_in "$pr" "$head" "$base" "$old" "$REBASE_WT" || rc=1
  _rebase_cleanup
  trap - EXIT INT TERM
  return "$rc"
}

_rebase_publish_in() {
  local pr="$1" head="$2" base="$3" old="$4" wt="$5" cur start wait="${ORCH_MERGE_REBASE_WAIT:-60}"
  local err="$ORCH_REPO/.orch/merge-rebase-git.err" st
  git worktree add -q --detach "$wt" "$old" 9>&- || { refuse "cannot add a worktree on $head"; return 1; }
  if ! git -C "$wt" rebase -q "origin/$base" >"$err" 2>&1 9>&-; then
    if [ -n "$(git -C "$wt" diff --name-only --diff-filter=U 9>&-)" ]; then
      refuse "behind origin/$base and the rebase conflicts: the worker rebases by hand"
    else
      refuse "rebase on origin/$base failed (not a conflict): $(tail -n 1 "$err")"
    fi
    git -C "$wt" rebase --abort 9>&- 2>/dev/null || true
    rm -f "$err"
    return 1
  fi
  rm -f "$err"
  if git -C "$wt" diff --name-only --no-renames "origin/$base" HEAD | _docs_only_paths; then
    printf 'merge-lock: docs-only diff, verify skipped\n' >&2
  else
    _rebase_verify "$wt" \
      || { refuse "verify failed after rebase on origin/$base (log: $ORCH_REPO/.orch/merge-rebase-verify.log)"; return 1; }
  fi
  NEW_OID="$(git -C "$wt" rev-parse HEAD)" || { refuse "cannot read the rebased head"; return 1; }
  git -C "$wt" push -q --force-with-lease="refs/heads/$head:$old" origin "HEAD:refs/heads/$head" 9>&- \
    || { refuse "the leased update of $head failed (head moved, or no write access)"; return 1; }
  # GitHub lags on headRefOid after a push: poll for the pushed sha. The clock starts
  # here, not before the rebase + verify (a long verify would eat the whole bound).
  start=$SECONDS
  while :; do
    cur="$(gh pr view "$pr" --json headRefOid -q .headRefOid 2>/dev/null 9>&-)" || cur=""
    [ "$cur" = "$NEW_OID" ] && break
    (( SECONDS - start < wait )) || { refuse "GitHub still shows head ${cur:-unknown}, not the rebased $NEW_OID"; return 1; }
    sleep "${ORCH_MERGE_REBASE_POLL:-1}"
  done
  # The push re-triggers CI: merge only on green (or none with ORCH_ALLOW_NO_CHECKS=1).
  st="$(orch_pr_checks_watch "$pr" 9>&-)" \
    || { refuse "checks ${st:-unknown} on the rebased head $NEW_OID"; return 1; }
}

merge_pr() {
  local pr="$1" head base oid allowed m
  head="$(gh pr view "$pr" --json headRefName -q .headRefName 2>/dev/null)" || head=""
  base="$(gh pr view "$pr" --json baseRefName -q .baseRefName 2>/dev/null)" || base=""
  [ -n "$head" ] && [ -n "$base" ] || { refuse "PR metadata unreadable"; return 1; }
  [ "$head" != "$base" ] || { refuse "head is the base branch $base"; return 1; }
  allowed="$(gh repo view --json rebaseMergeAllowed -q .rebaseMergeAllowed 2>/dev/null)" || allowed=""
  [ "$allowed" = true ] || { refuse "the repo does not allow rebase merges (rebaseMergeAllowed=${allowed:-unreadable})"; return 1; }
  git fetch -q origin "$base" "$head" 9>&- || { refuse "git fetch origin $base $head failed"; return 1; }
  oid="$(git rev-parse "origin/$head")" || { refuse "cannot read origin/$head"; return 1; }
  if ! git merge-base --is-ancestor "origin/$base" "$oid"; then
    NEW_OID=""
    _rebase_publish "$pr" "$head" "$base" "$oid" || return 1
    oid="$NEW_OID"
  fi
  m="$(orch_pr_mergeable "$pr" 9>&-)" || { refuse "not mergeable (mergeable=${m:-UNKNOWN})"; return 1; }
  GH_PROMPT_DISABLED=1 gh pr merge "$pr" --rebase --match-head-commit "$oid" </dev/null 9>&- \
    || { refuse "gh pr merge --rebase failed"; return 1; }
  printf 'merge-lock: merged PR #%s (%s at %s, --rebase)\n' "$pr" "$head" "$oid" >&2
}

if ! orch_merge_lock_acquire; then
  printf 'merge-lock: %s/.orch/merge.lock still held (ORCH_MERGE_LOCK_WAIT)\n' "$ORCH_REPO" >&2
  exit 75
fi
rc=0
if [ -n "$MERGE_PR" ]; then
  merge_pr "$MERGE_PR" || rc=1
else
  "$@" 9>&- || rc=$?
fi
orch_merge_lock_release
# After release: the reconcile PR takes this same lock. A non-zero return must
# not fail a merge GitHub already landed (set -e).
if [ -n "$MERGE_PR" ] && [ "$rc" -eq 0 ]; then
  ORCH_ROOT="${ORCH_ROOT:-$ROOT}" orch_board_reconcile "$ORCH_REPO" || true
fi
exit "$rc"
