#!/usr/bin/env bash
# init.sh — scaffold foam project memory into a target git repository.
#
# Copies templates from ai-dev-kit (never commits — you git add/commit when ready).
#
# Usage:
#   ./init.sh [--dry-run] [--force] [TARGET_DIR]
#
# TARGET_DIR defaults to git rev-parse --show-toplevel or cwd.
set -euo pipefail

SKILL_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SCAFFOLD="$SKILL_DIR/templates/scaffold"
DRY=0
FORCE=0
TARGET=""

log() { printf '%s\n' "$*"; }

die() { printf 'init.sh: %s\n' "$*" >&2; exit 1; }

usage() {
  sed -n '2,12p' "$0"
  exit 0
}

resolve_target() {
  if [ -n "$TARGET" ]; then
    cd "$TARGET" || die "cannot cd to $TARGET"
  fi
  if git rev-parse --show-toplevel >/dev/null 2>&1; then
    cd "$(git rev-parse --show-toplevel)"
  fi
  pwd
}

# Copy file or tree: src_rel → dest under repo root.
# --force overwrites template files in place; it never deletes anything.
install_path() {
  local src="$SCAFFOLD/$1"
  local dest="$REPO_ROOT/$1"
  if [ ! -e "$src" ]; then
    return 0
  fi
  if { [ -e "$dest" ] || [ -L "$dest" ]; } && [ "$FORCE" != 1 ]; then
    log "skip $1 (exists; use --force to overwrite template files)"
    return 0
  fi
  if [ "$DRY" = 1 ]; then
    log "DRY  copy $1"
    return 0
  fi
  mkdir -p "$(dirname "$dest")"
  if [ -d "$src" ]; then
    mkdir -p "$dest"
    cp -R "$src/." "$dest/"
  else
    cp "$src" "$dest"
  fi
  log "add  $1"
}

# ADR-025: foam/prd and foam/plans. A repo still on a root <kind>/ gets no
# foam/<kind>/ here: its template.md would clash with migrate-layout.sh.
# $2 is 1 when foam/<kind> existed before this run.
install_layout_dir() {
  local kind="$1" had="$2"
  if [ ! -d "$REPO_ROOT/$kind" ]; then
    install_path "foam/$kind"
    return
  fi
  if [ "$had" = 0 ] && [ -f "$REPO_ROOT/foam/$kind/template.md" ]; then
    # Only the copy the foam/ install just made.
    rm "$REPO_ROOT/foam/$kind/template.md"
    rmdir "$REPO_ROOT/foam/$kind"
  fi
  log "skip foam/$kind (legacy $kind/ exists; run migrate-layout.sh)"
}

merge_agents_snippet() {
  local setup="$SKILL_DIR/../cda-agents/scripts/setup-agents.sh"
  if [ -f "$setup" ]; then
    local args=(--type auto)
    [ "$DRY" = 1 ] && args+=(--dry-run)
    [ "$FORCE" = 1 ] && args+=(--force)
    log "# AGENTS.md via cda-agents"
    bash "$setup" "${args[@]}" "$REPO_ROOT"
    return
  fi

  local snippet="$SCAFFOLD/AGENTS.md.snippet"
  local agents="$REPO_ROOT/AGENTS.md"
  local marker="## Project memory"

  if [ ! -f "$agents" ]; then
    log "hint: no AGENTS.md — run cda-agents or copy AGENTS.md.snippet"
    if [ "$DRY" = 1 ]; then
      log "DRY  would create AGENTS.md from snippet"
    elif [ "$FORCE" = 1 ] || [ ! -f "$agents" ]; then
      cp "$snippet" "$agents"
      log "add  AGENTS.md (from snippet)"
    fi
    return
  fi

  if grep -qF "$marker" "$agents" 2>/dev/null; then
    log "ok   AGENTS.md already has § Project memory"
    return
  fi

  if [ "$DRY" = 1 ]; then
    log "DRY  append AGENTS.md.snippet to AGENTS.md"
    return
  fi

  {
    printf '\n'
    cat "$snippet"
  } >> "$agents"
  log "append AGENTS.md § Project memory"
}

main() {
  while [ $# -gt 0 ]; do
    case "$1" in
      --dry-run) DRY=1;;
      --force) FORCE=1;;
      -h|--help) usage;;
      -*) die "unknown option: $1";;
      *) TARGET="$1";;
    esac
    shift
  done

  [ -d "$SCAFFOLD" ] || die "scaffold not found: $SCAFFOLD"

  REPO_ROOT="$(resolve_target)"
  log "repo : $REPO_ROOT"
  log "from : $SCAFFOLD"
  log ""

  # Directories and files (order matters for parents)
  local had_prd=0 had_plans=0
  [ ! -d "$REPO_ROOT/foam/prd" ] || had_prd=1
  [ ! -d "$REPO_ROOT/foam/plans" ] || had_plans=1
  install_path "foam"
  install_layout_dir prd "$had_prd"
  install_layout_dir plans "$had_plans"
  install_path ".foam"
  install_path ".vscode"
  install_path ".cursor"

  merge_agents_snippet

  log ""
  log "done."
  log "Next:"
  log "  1. Edit foam/product/vision.md"
  log "  2. bash $SKILL_DIR/scripts/import-kanban.sh   # if GitHub repo"
  log "  3. bash $SKILL_DIR/scripts/import-board.sh    # one-shot GH issues → foam/board"
  log "  4. git add foam .foam .vscode .cursor AGENTS.md"
  log "  5. git commit -m \"docs: scaffold foam project memory\""
}

main "$@"
