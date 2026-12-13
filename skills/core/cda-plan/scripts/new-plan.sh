#!/usr/bin/env bash
# new-plan.sh — create an implementation plan from PRD + Kanban issue.
#
# Usage:
#   ./new-plan.sh [--dry-run] [--force] [--status STATUS] ISSUE_NUMBER [slug]
#
# Requires: existing PRD for the issue (cda-prd), gh, foam/; writes foam/plans/ (ADR-025)
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=../../cda-prd/scripts/_lib.sh
source "$SCRIPT_DIR/../../cda-prd/scripts/_lib.sh"

SKILL_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
TEMPLATE="${FOAM_PLAN_TEMPLATE:-$SKILL_DIR/../cda-foam/templates/scaffold/foam/plans/template.md}"
DRY=0
FORCE=0
STATUS="draft"
ISSUE=""
SLUG=""

log() { printf '%s\n' "$*"; }
die() { printf 'new-plan.sh: %s\n' "$*" >&2; exit 1; }

usage() {
  sed -n '2,8p' "$0"
  exit 0
}

prefill_plan() {
  local dest="$1" title="$2" url="$3" num="$4" slug="$5" st="$6" prd_base="$7"
  local adr_table="" adr
  local kw up="../" top="../../" prd_link
  # Links are relative to the plan: `up` reaches foam/, `top` the repo root.
  case "$dest" in
    "$ROOT"/foam/plans/*) ;;
    *) up="../foam/"; top="../" ;;
  esac
  case "$PRD" in
    "$ROOT"/foam/prd/*) prd_link="${up}prd/$prd_base" ;;
    *) prd_link="${top}prd/$prd_base" ;;
  esac
  # First 3 title words of 4+ chars, as an alternation ("foo|bar|baz").
  kw="$(printf '%s' "$title" | tr '[:upper:]' '[:lower:]' | tr -c 'a-z0-9\n' ' ' \
    | awk '{ for (i=1; i<=NF && n<3; i++) if (length($i) >= 4) { printf "%s%s", (n++ ? "|" : ""), $i } }')"

  # Empty kw would make grep -E match every ADR.
  if [ -n "$kw" ]; then
    while IFS= read -r adr; do
      [ -n "$adr" ] || continue
      adr_table="${adr_table}| [[${up}decisions/${adr}|${adr}]] | _(review)_ |"$'\n'
    done < <(search_related_adrs "$ROOT" "$kw" || true)
  fi

  [ -n "$adr_table" ] || adr_table="| _(none matched — add ADRs manually)_ | … |"$'\n'

  # Free text goes via env: awk -v interprets backslashes (e.g. "\n" in titles).
  PLAN_TITLE="$title" PLAN_URL="$url" PLAN_ST="$st" PLAN_ADRS="$adr_table" \
    awk -v num="$num" -v slug="$slug" -v date="$(today)" -v prd="$prd_base" -v prdlink="$prd_link" '
    BEGIN { title = ENVIRON["PLAN_TITLE"]; url = ENVIRON["PLAN_URL"]; st = ENVIRON["PLAN_ST"]
            adrs = ENVIRON["PLAN_ADRS"]; inadr=0 }
    /^# PLAN-XXX/ { print "# PLAN-" num " — " title; next }
    /^- \*\*Status\*\*/ { print "- **Status**: " st; next }
    /^- \*\*PRD\*\*/ { print "- **PRD**: [[" prdlink "|" prd "]]"; next }
    /^- \*\*GitHub\*\*/ { print "- **GitHub**: [#" num "](" url ")"; next }
    /^- \*\*Date\*\*/ { print "- **Date**: " date; next }
    /^## Constraints \(from ADRs\)/ { print; print ""; print "| ADR | Constraint |"; print "| --- | ---------- |"; printf "%s", adrs; inadr=1; next }
    inadr && /^\| ADR \|/ { next }
    inadr && /^\| \[\[/ { next }
    inadr && /^Do not violate/ { inadr=0 }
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
  [ -d "$ROOT/foam" ] || die "missing foam/ — run foam init first"

  DATA="$(issue_json "$ISSUE")" || die "cannot read issue #$ISSUE"

  PRD="$(find_prd_for_issue "$ISSUE" "$ROOT" || true)"
  if [ -z "$PRD" ]; then
    # cda-dev children carry no PRD: fall back to the epic named under "## Parent".
    PARENT="$(printf '%s' "$DATA" | jq -r '.body // ""' | tr -d '\r' | awk '
      /^##[[:space:]]+Parent[[:space:]]*$/ { p=1; next }
      p && /^##/ { exit }
      p && match($0, /#[0-9]+/) { print substr($0, RSTART+1, RLENGTH-1); exit }')"
    [ -n "$PARENT" ] && PRD="$(find_prd_for_issue "$PARENT" "$ROOT" || true)"
    [ -n "$PRD" ] || die "no PRD for issue #$ISSUE${PARENT:+ nor its parent #$PARENT} — run cda-prd/scripts/new-prd.sh first"
  fi
  TITLE="$(printf '%s' "$DATA" | jq -r .title)"
  URL="$(printf '%s' "$DATA" | jq -r .url)"
  PRD_BASE="$(basename "$PRD" .md)"

  [ -z "$SLUG" ] && SLUG="$(slugify "$TITLE")"
  DEST="$ROOT/foam/plans/PLAN-${ISSUE}-${SLUG}.md"
  # --force on a not-yet-migrated plan rewrites it in place: never two files.
  [ -e "$DEST" ] || [ ! -f "$ROOT/plans/PLAN-${ISSUE}-${SLUG}.md" ] || DEST="$ROOT/plans/PLAN-${ISSUE}-${SLUG}.md"

  EXISTING="$(find_plan_for_issue "$ISSUE" "$ROOT" || true)"
  if [ -n "$EXISTING" ] && [ "$FORCE" != 1 ]; then
    log "ok   plan exists: $EXISTING (use --force to overwrite)"
    exit 0
  fi

  log "repo : $ROOT"
  log "issue: #$ISSUE"
  log "prd  : ${PRD#"$ROOT"/}"
  log "file : ${DEST#"$ROOT"/}"

  if [ "$DRY" = 1 ]; then
    log "DRY  would create $DEST"
    exit 0
  fi

  mkdir -p "$(dirname "$DEST")"
  cp "$TEMPLATE" "$DEST"
  prefill_plan "$DEST" "$TITLE" "$URL" "$ISSUE" "$SLUG" "$STATUS" "$PRD_BASE"
  log "add  $DEST"
  log ""
  log "Next:"
  log "  1. Fill tasks, technical approach, test plan"
  log "  2. Verify ADR constraint table"
  log "  3. Kanban: claim issue → In progress (cda-kanban workflow B)"
  log "  4. Implement against checklist; PR with Closes #$ISSUE"
}

main "$@"
