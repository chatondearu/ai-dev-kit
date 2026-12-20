#!/usr/bin/env bash
# shellcheck shell=bash
# Source-only library (no main). Verification loop runner for workers.

# orch_layout_find: PRDs and plans are read from foam/<kind>/ only (ADR-025).
# shellcheck source=../../../cda-foam/scripts/layout.sh
source "$(dirname "${BASH_SOURCE[0]}")/../../../cda-foam/scripts/layout.sh"

orch_render_prompt() {
  local template="$1"
  local dest="$2"
  shift 2
  local content
  content="$(cat "$template")"
  while [ $# -gt 0 ]; do
    local kv="$1"
    local k="${kv%%=*}"
    local v="${kv#*=}"
    content="${content//\{\{$k\}\}/$v}"
    shift
  done
  # Replace any remaining {{...}} placeholders with N/A
  content="$(printf '%s\n' "$content" | sed -E 's/\{\{[A-Za-z0-9_]+\}\}/N\/A/g')"
  mkdir -p "$(dirname "$dest")"
  printf '%s\n' "$content" >"$dest"
}

# Resolve worker prompt context: sets ORCH_PRD_PATH, ORCH_EPIC, ORCH_CONSTRAINTS
# (literal `none` when missing). PRD = foam/prd/PRD-<issue>-*.md, else the PRD of the
# parent named under `## Parent` / `Part of #N` (same lookup as cda-plan/new-plan.sh).
# Optional 3rd arg is the issue body; fetched with gh when omitted.
orch_resolve_context() {
  local root="$1" issue="$2" body="" parent="" n adr
  if [ $# -ge 3 ]; then
    body="$3"
  elif command -v gh >/dev/null 2>&1 && [[ "$issue" =~ ^[0-9]+$ ]]; then
    # A foam-only slug has no GitHub issue to fetch (ADR-016).
    body="$(gh issue view "$issue" --json body -q .body 2>/dev/null || true)"
  fi
  ORCH_PRD_PATH="" ORCH_EPIC="none" ORCH_CONSTRAINTS=""
  parent="$(printf '%s' "$body" | tr -d '\r' | awk '
    /^##[[:space:]]+Parent[[:space:]]*$/ { p=1; next }
    p && /^##/ { p=0 }
    (p || /^Part of /) && match($0, /#[0-9]+/) { print substr($0, RSTART+1, RLENGTH-1); exit }')"
  [ -n "$parent" ] && ORCH_EPIC="$parent"
  for n in "$issue" "$parent"; do
    [ -n "$n" ] || continue
    ORCH_PRD_PATH="$(orch_layout_find prd "PRD-${n}-*.md" "$root")"
    [ -n "$ORCH_PRD_PATH" ] && break
  done
  ORCH_PRD_PATH="${ORCH_PRD_PATH#"$root"/}"
  [ -n "$ORCH_PRD_PATH" ] || ORCH_PRD_PATH="none"
  for adr in "$root"/foam/decisions/ADR-*.md; do
    [ -f "$adr" ] || continue
    case "$adr" in */ADR-template.md) continue ;; esac
    adr="${adr##*/}"
    ORCH_CONSTRAINTS="${ORCH_CONSTRAINTS:+$ORCH_CONSTRAINTS, }${adr%.md}"
  done
  [ -n "$ORCH_CONSTRAINTS" ] || ORCH_CONSTRAINTS="none"
}

# Fail loud if export -f did not expose the worker entry to a child bash.
orch_assert_exported() {
  if ! bash -c 'type orch_loop_worker' >/dev/null 2>&1; then
    printf 'orch: export failed — orch_loop_worker not visible to child bash (declare -F / export -f). Use skill-only fallback or cda-graph graph-node.sh + Cursor Task.\n' >&2
    return 1
  fi
}

# Workers run under `bash -c`: export every harness function (orch_* / _orch_*) so
# no helper goes missing in the child (e.g. _orch_verify_is_allowed for pr-fix).
# Always use declare -F — some agent wrappers ship bash without compgen.
orch_export_functions() {
  local line name
  while IFS= read -r line; do
    name="${line##* }"
    case "$name" in
      orch_*|_orch_*) export -f "$name" ;;
    esac
  done < <(declare -F)
  orch_assert_exported
}

# One worker loop for both modes (lib/graph.sh): --no-graph only stops current.json
# writes, it never skips the grounding verifier (ADR-006).
orch_loop_worker() { orch_graph_worker "$@"; }

# Independent review gate (ADR-006): run an already rendered reviewer.md prompt in a
# fresh agent call. A parent-set ORCH_TIER is kept (the review matches that tier);
# otherwise the reviewer role default applies (medium, ADR-024). Log to RLOG.
# Prompt and verdict live in ORCH_REVIEW_DIR (prompt.md, verdict:
# a mktemp dir outside the worktree, passed through the environment and hidden from
# the agent's own environment). The verdict (`approved` | `changes_requested`) is read
# only from that file, never from stdout, where the reviewed diff itself can print a
# verdict line (M14). Returns 0 approved, 1 changes_requested, 3 review error: verdict
# `error`, no or unreadable verdict, a non-zero reviewer exit (M11) or no review dir.
# The gate never runs a fix iteration on 3 (ADR-006 amendment 2026-12-20).
orch_review_run() {
  local wt="$1" rlog="$2" dir="${ORCH_REVIEW_DIR:-}" vfile verdict rc
  [ -n "$dir" ] && [ -f "$dir/prompt.md" ] \
    || { printf 'orch review: no review dir (ORCH_REVIEW_DIR); failing closed\n' >&2; return 3; }
  vfile="$dir/verdict"
  rm -f "$vfile" 2>/dev/null || true
  ORCH_REVIEW_DIR= ORCH_ROLE=reviewer orch_agent_run "$wt" "$dir/prompt.md" 2>&1 | tee "$rlog" >&2
  rc="${PIPESTATUS[0]}"
  if [ "$rc" -ne 0 ]; then
    printf 'orch review: reviewer exited %s; review error\n' "$rc" >&2
    return 3
  fi
  verdict="$(tr -d '[:space:]' <"$vfile" 2>/dev/null || true)"
  case "$verdict" in
    approved) return 0 ;;
    changes_requested) return 1 ;;
    error) return 3 ;;
    *) printf 'orch review: no verdict written; review error\n' >&2; return 3 ;;
  esac
}

# Append the reviewer findings to a worker prompt; prints the new prompt path.
orch_review_fix_prompt() {
  local prompt="$1" wt="$2" rlog="$3"
  local dest="$wt/.orch/worker-prompt-review-fix.md"
  {
    cat "$prompt"
    printf '\n\n## Review findings (changes_requested)\n\nFix these, re-run verify, commit and push to the same branch. Do not merge.\n\n'
    cat "$rlog"
  } >"$dest"
  printf '%s\n' "$dest"
}

# Bounded background pool shared by orch.sh and graph.sh. Callers run
# `orch_pool_slot MAX`, start a job with `&`, then `orch_pool_add $!`; finish
# with `orch_pool_drain`. Needs bash >= 4.3 for `wait -n`.
ORCH_POOL_PIDS=()

orch_pool_reap() {
  local pid still=()
  for pid in "${ORCH_POOL_PIDS[@]}"; do
    if kill -0 "$pid" 2>/dev/null; then still+=("$pid"); else wait "$pid" 2>/dev/null || true; fi
  done
  ORCH_POOL_PIDS=("${still[@]}")
}

orch_pool_slot() {
  orch_pool_reap
  while [ "${#ORCH_POOL_PIDS[@]}" -ge "$1" ]; do
    # wait -n returns the finished job's status; a failed worker is not an error here.
    wait -n 2>/dev/null || sleep 0.05
    orch_pool_reap
  done
}

orch_pool_add() { ORCH_POOL_PIDS+=("$1"); }

orch_pool_drain() {
  local pid
  for pid in "${ORCH_POOL_PIDS[@]}"; do wait "$pid" || true; done
  ORCH_POOL_PIDS=()
}
