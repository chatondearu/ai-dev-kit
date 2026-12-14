#!/usr/bin/env bash
# shellcheck shell=bash
# Source-only library (no main).
#
# Frontier gating: a Ready child is dispatchable only when every issue it
# declares as a blocker is already closed. Blockers are recorded on the child
# body with a line:
#
#     Blocked by: #12, owner/other-repo#15
#
# `#N` is an issue in the repo under dispatch. `owner/repo#N` is that issue
# in another repo. This is the same dependency language cda-explore uses, so
# a decision that graduates into implementation keeps one blocking convention
# end to end.

# Numeric GitHub issue ids vs foam-only card slugs (ADR-016).
orch_is_issue_number() {
  [[ "$1" =~ ^[0-9]+$ ]]
}

# Resolve GitHub owner/repo for `gh --repo` (not a filesystem path).
orch_gh_repo_slug() {
  local repo="$1"
  if [[ "$repo" == */* && "$repo" != /* ]]; then
    printf '%s\n' "$repo"
    return 0
  fi
  local slug
  # An inherited GH_REPO (e.g. from a parent orch on another repo) would override cwd.
  slug="$(cd "$repo" && env -u GH_REPO gh repo view --json nameWithOwner -q .nameWithOwner 2>/dev/null || true)"
  if [ -n "$slug" ]; then
    printf '%s\n' "$slug"
    return 0
  fi
  return 1
}

# Pure parser: echo the space-separated blocker tokens on the first
# `Blocked by:` line. Case-insensitive. Same-repo `#N` becomes `N`.
# Cross-repo `owner/repo#N` is kept whole, so it is not also read as `#N`
# in the dispatch repo. Trailing prose ("ADR-004", "PR 3") is ignored.
# No network. Echoes nothing when absent.
orch_parse_blockers() {
  local body="$1" line
  line="$(printf '%s\n' "$body" \
    | grep -iE '^[[:space:]]*blocked[[:space:]]+by[[:space:]]*:' | head -n 1 || true)"
  # Cross-repo alternative is first so `owner/repo#N` is one token, not `#N`.
  printf '%s\n' "$line" \
    | grep -oE '[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#[0-9]+|#[0-9]+' \
    | awk '
      {
        tok = $0
        if (tok ~ /^#[0-9]+$/) sub(/^#/, "", tok)
        if (!seen[tok]++) print tok
      }
    ' | tr '\n' ' ' | sed 's/[[:space:]]*$//' || true
}

# gh wrapper: echo CLOSED, OPEN, or MISSING. MISSING when gh cannot resolve
# the issue. Callers hold that ref with an explicit not-found reason instead
# of reporting it as open. `$ref` is `N` (same repo) or `owner/repo#N`.
# shortcut: any gh failure is MISSING, including rate limit and network
# errors; split those when a stable stderr marker exists.
orch_issue_state() {
  local repo="$1" ref="$2" state target num
  if [[ "$ref" == */*#* ]]; then
    target="${ref%#*}"
    num="${ref##*#}"
  else
    target="$repo"
    num="$ref"
  fi
  state="$(gh issue view "$num" --repo "$target" --json state -q .state 2>/dev/null || true)"
  case "$state" in
    CLOSED|OPEN) printf '%s\n' "$state" ;;
    *) printf 'MISSING\n' ;;
  esac
}

# Human fragment for one HELD_REASON token (no "holding" prefix).
#   15                      → blocked by open #15
#   owner/repo#15           → blocked by open owner/repo#15
#   missing:15              → blocker #15 not found
#   missing:owner/repo#15   → blocker owner/repo#15 not found
#   body-fetch-failed       → body fetch failed
orch_held_phrase() {
  local reason="$1" ref
  case "$reason" in
    body-fetch-failed)
      printf 'body fetch failed'
      ;;
    missing:*)
      ref="${reason#missing:}"
      if [[ "$ref" != */* ]]; then
        ref="#$ref"
      fi
      printf 'blocker %s not found' "$ref"
      ;;
    */*#*)
      printf 'blocked by open %s' "$reason"
      ;;
    *)
      printf 'blocked by open #%s' "$reason"
      ;;
  esac
}

# Progress-board text. Always starts with "waiting on #" so a held child is
# not reported as a worker terminal (cdamux_state.sh). A bare issue number
# stays "waiting on #N". Unresolved tokens use the human phrase so "missing:"
# and "body-fetch-failed" are not shown raw.
orch_held_board_reason() {
  local reason="$1"
  case "$reason" in
    missing:*|body-fetch-failed)
      printf 'waiting on #%s' "$(orch_held_phrase "$reason")"
      ;;
    *)
      printf 'waiting on #%s' "$reason"
      ;;
  esac
}

# Clause after "blocked — " on the end-of-run summary. Same-repo and open
# cross-repo stay "waiting on #<token>". Unresolved refs use the human phrase.
orch_held_summary_clause() {
  local reason="$1"
  case "$reason" in
    missing:*|body-fetch-failed)
      orch_held_phrase "$reason"
      ;;
    *)
      printf 'waiting on #%s' "$reason"
      ;;
  esac
}

# Partition issue numbers into the dispatchable frontier and the held set.
# Sets three global arrays for the caller:
#   FRONTIER_IDS  — ids whose blockers are all closed (or that declare none)
#   HELD_IDS      — ids with at least one open blocker
#   HELD_REASON   — parallel to HELD_IDS: open blocker token (`15` or
#                   `owner/repo#15`), `missing:<token>` when unresolved, or
#                   `body-fetch-failed`
# Fail-closed on a body-fetch error (can't verify blockers → hold), so a flaky
# gh never silently clears dependencies. Empty body with successful fetch is OK.
orch_frontier_partition() {
  local repo="$1"; shift
  FRONTIER_IDS=(); HELD_IDS=(); HELD_REASON=()
  local id body blockers b open_blocker raw gh_rc
  for id in "$@"; do
    gh_rc=0
    raw="$(gh issue view "$id" --repo "$repo" --json body 2>/dev/null)" || gh_rc=$?
    if [ "$gh_rc" -ne 0 ] || [ -z "$raw" ]; then
      HELD_IDS+=("$id"); HELD_REASON+=("body-fetch-failed")
      continue
    fi
    body="$(printf '%s' "$raw" | jq -r '.body // empty' 2>/dev/null || true)"
    blockers="$(orch_parse_blockers "$body")"
    open_blocker=""
    for b in $blockers; do
      case "$(orch_issue_state "$repo" "$b")" in
        CLOSED) ;;
        OPEN) open_blocker="$b"; break ;;
        *) open_blocker="missing:$b"; break ;;
      esac
    done
    if [ -n "$open_blocker" ]; then
      HELD_IDS+=("$id"); HELD_REASON+=("$open_blocker")
    else
      FRONTIER_IDS+=("$id")
    fi
  done
}
