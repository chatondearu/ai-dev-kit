#!/usr/bin/env bash
# orch_resolve_context: real PRD/EPIC/ADR values in the rendered worker prompt.
set -euo pipefail
TROOT="$(cd "$(dirname "$0")" && pwd)"
source "$TROOT/helpers.sh"
source "$TROOT/../lib/loop.sh"
TPL="$TROOT/../../prompts/worker.md"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
REPO="$TMP/repo"
mkdir -p "$REPO/foam/prd" "$REPO/foam/decisions"
: >"$REPO/foam/prd/PRD-90-epic.md"
: >"$REPO/foam/decisions/ADR-001-first.md"
: >"$REPO/foam/decisions/ADR-002-second.md"
: >"$REPO/foam/decisions/ADR-template.md"

render() { # issue body
  orch_resolve_context "$REPO" "$1" "$2"
  orch_render_prompt "$TPL" "$TMP/out.md" "ISSUE=$1" "BRANCH=feat/$1-issue-$1" "WORKTREE=$TMP" "REPO_ROOT=$REPO" \
    "TITLE=t" "PLAN_PATH=none" "BRIEF_PATH=none" "LANE=full" "BOARD=/k/foam-board.sh" \
    "PRD_PATH=$ORCH_PRD_PATH" "EPIC=$ORCH_EPIC" "CONSTRAINTS=$ORCH_CONSTRAINTS" "DEFAULT_BRANCH=develop"
  cat "$TMP/out.md"
}

# Issue that owns a PRD
out="$(render 90 "")"
assert_contains "$out" 'foam/prd/PRD-90-epic.md' "own PRD"
assert_contains "$out" 'ADR-001-first, ADR-002-second' "ADR list"
[[ "$out" != *ADR-template* ]] && PASSES=$((PASSES + 1)) || { FAILS=$((FAILS + 1)); echo "FAIL template listed" >&2; }
[[ "$out" != *N/A* ]] && PASSES=$((PASSES + 1)) || { FAILS=$((FAILS + 1)); echo "FAIL N/A left in prompt" >&2; }

# The worker prompt names the real branch the harness looks the PR up on
assert_contains "$out" 'Branch: `feat/90-issue-90`' "worker prompt names the branch"

# Child issue: PRD and epic come from `## Parent`
out="$(render 97 $'## Parent\n\n#90\n\n## Plan')"
assert_contains "$out" 'foam/prd/PRD-90-epic.md' "parent PRD"
assert_contains "$out" 'parent `#90`' "epic number"

# ADR-025: a root prd/ is ignored
rm -rf "$REPO/foam/prd"
mkdir -p "$REPO/prd"
: >"$REPO/prd/PRD-90-epic.md"
orch_resolve_context "$REPO" 90 ""
assert_eq "$ORCH_PRD_PATH" "none" "root prd ignored"

# Plan lookup: foam/plans only. A root plans/ is ignored. Worktree foam/ before the checkout.
WT="$TMP/wt"
mkdir -p "$WT" "$REPO/plans"
: >"$REPO/plans/PLAN-90-x.md"
assert_eq "$(orch_layout_find plans 'PLAN-90-*.md' "$WT" "$REPO")" "" "root plan ignored"
mkdir -p "$REPO/foam/plans"
: >"$REPO/foam/plans/PLAN-90-x.md"
assert_eq "$(orch_layout_find plans 'PLAN-90-*.md' "$WT" "$REPO")" "$REPO/foam/plans/PLAN-90-x.md" "foam plan"
mkdir -p "$WT/plans" "$WT/foam/plans"
: >"$WT/plans/PLAN-90-x.md"
assert_eq "$(orch_layout_find plans 'PLAN-90-*.md' "$WT" "$REPO")" "$REPO/foam/plans/PLAN-90-x.md" "worktree root plan ignored"
: >"$WT/foam/plans/PLAN-90-x.md"
assert_eq "$(orch_layout_find plans 'PLAN-90-*.md' "$WT" "$REPO")" "$WT/foam/plans/PLAN-90-x.md" "worktree foam plan first"

# No PRD anywhere → `none`, not N/A
out="$(render 55 "")"
assert_contains "$out" 'Epic PRD: `none` (parent `#none`)' "no PRD"
rm -f "$REPO"/foam/decisions/*.md
orch_resolve_context "$REPO" 55 ""
assert_eq "$ORCH_CONSTRAINTS" "none" "no ADRs"

summary
