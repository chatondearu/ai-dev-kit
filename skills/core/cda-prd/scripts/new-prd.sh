#!/usr/bin/env bash
# new-prd.sh — create or refresh a PRD from a GitHub Kanban issue.
#
# Usage:
#   ./new-prd.sh [--dry-run] [--force] [--status STATUS] ISSUE_NUMBER [slug]
#
# Requires: gh, git, foam scaffold (foam/); writes foam/prd/ (ADR-025)
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=_lib.sh
source "$SCRIPT_DIR/_lib.sh"

SKILL_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
TEMPLATE="${FOAM_PRD_TEMPLATE:-$SKILL_DIR/../cda-foam/templates/scaffold/foam/prd/template.md}"
DRY=0
FORCE=0
STATUS="draft"
ISSUE=""
SLUG=""

log() { printf '%s\n' "$*"; }
die() { printf 'new-prd.sh: %s\n' "$*" >&2; exit 1; }

usage() {
  sed -n '2,8p' "$0"
  exit 0
}

prefill_from_issue() {
  local dest="$1" title="$2" url="$3" body="$4" num="$5" slug="$6" st="$7"
  local problem
  problem="$(printf '%s' "$body" | awk '/^## Goal/{f=1;next} f&&/^## /{exit} f')"
  [ -n "$problem" ] || problem="$(printf '%s' "$body" | head -n 20)"

  # Free text goes via env: awk -v interprets backslashes and BSD awk rejects newlines.
  PRD_PROBLEM="$problem" PRD_TITLE="$title" PRD_URL="$url" PRD_ST="$st" \
    awk -v num="$num" -v slug="$slug" -v date="$(today)" '
    BEGIN { problem = ENVIRON["PRD_PROBLEM"]; title = ENVIRON["PRD_TITLE"]
            url = ENVIRON["PRD_URL"]; st = ENVIRON["PRD_ST"] }
    /^# PRD-XXX/ { print "# PRD-" num " — " title; next }
    /^- \*\*Status\*\*/ { print "- **Status**: " st; next }
    /^- \*\*GitHub\*\*/ { print "- **GitHub**: [#" num "](" url ")"; next }
    /^- \*\*Date\*\*/ { print "- **Date**: " date; next }
    /^## Problem/ { print; inprob=1; next }
    inprob && /^## / { inprob=0 }
    inprob && NR>1 && problem != "" && !filled {
      print; print ""; print problem; filled=1; next
    }
    /^`(foam\/)?plans\/PLAN-XXX/ {
      print "`foam/plans/PLAN-" num "-" slug ".md` from `foam/plans/template.md`"; next
    }
    { print }
  ' "$dest" > "${dest}.tmp" && mv "${dest}.tmp" "$dest"
}

main() {
  while [ $# -gt 0 ]; do
    case "$1" in
      --dry-run) DRY=1;;
      --force) FORCE=1;;
      --status) STATUS="${2:?}"; shift;;
      -h|--help) usage;;
      -*) die "unknown option: $1";;
      *)
        if [ -z "$ISSUE" ]; then ISSUE="$1"
        else SLUG="$1"; fi
        ;;
    esac
    shift
  done

  [ -n "$ISSUE" ] || die "ISSUE_NUMBER required"
  [[ "$ISSUE" =~ ^[0-9]+$ ]] || die "ISSUE_NUMBER must be numeric"

  ROOT="$(repo_root)"
  [ -f "$TEMPLATE" ] || die "template not found: $TEMPLATE"
  [ -d "$ROOT/foam" ] || die "missing foam/ — run cda-foam init or setup-agents --init-foam"

  DATA="$(issue_json "$ISSUE")" || die "cannot read issue #$ISSUE (gh auth?)"
  TITLE="$(printf '%s' "$DATA" | jq -r .title)"
  BODY="$(printf '%s' "$DATA" | jq -r '.body // ""')"
  URL="$(printf '%s' "$DATA" | jq -r .url)"

  [ -z "$SLUG" ] && SLUG="$(slugify "$TITLE")"
  DEST="$ROOT/foam/prd/PRD-${ISSUE}-${SLUG}.md"
  # --force on a not-yet-migrated PRD rewrites it in place: never two files.
  [ -e "$DEST" ] || [ ! -f "$ROOT/prd/PRD-${ISSUE}-${SLUG}.md" ] || DEST="$ROOT/prd/PRD-${ISSUE}-${SLUG}.md"

  EXISTING="$(find_prd_for_issue "$ISSUE" "$ROOT" || true)"
  if [ -n "$EXISTING" ] && [ "$FORCE" != 1 ]; then
    log "ok   PRD exists: $EXISTING (use --force to overwrite)"
    exit 0
  fi

  log "repo : $ROOT"
  log "issue: #$ISSUE $TITLE"
  log "file : ${DEST#"$ROOT"/}"

  if [ "$DRY" = 1 ]; then
    log "DRY  would create $DEST"
    exit 0
  fi

  mkdir -p "$(dirname "$DEST")"
  cp "$TEMPLATE" "$DEST"
  prefill_from_issue "$DEST" "$TITLE" "$URL" "$BODY" "$ISSUE" "$SLUG" "$STATUS"
  append_prd_index_row "$ROOT" "$DEST" "$STATUS"
  log "add  $DEST"
  log ""
  log "Next:"
  log "  1. Complete PRD (goals, requirements, ADR links)"
  log "  2. Search foam/decisions/ and confront with ADRs"
  log "  3. cda-plan: bash .../cda-plan/scripts/new-plan.sh $ISSUE"
  log "  4. Kanban: move issue to Ready when PRD is approved (cda-kanban)"
}

main "$@"
