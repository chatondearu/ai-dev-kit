#!/usr/bin/env bash
# shellcheck shell=bash
# Source-only. Where PRDs and plans are read from (ADR-025): foam/<kind>/ first, then the
# legacy root <kind>/. New files always go to foam/<kind>/. The fallback goes away once
# every project has migrated (scripts/migrate-layout.sh).
# The orch_ prefix is required: orch.sh only exports orch_* functions to its workers.

# orch_layout_find <prd|plans> <glob> <root>... : print the first match, trying both layouts
# of a root before the next root. Prints nothing (still 0) when there is none.
orch_layout_find() {
  local kind="$1" glob="$2" root dir f
  shift 2
  for root in "$@"; do
    for dir in "$root/foam/$kind" "$root/$kind"; do
      # $glob is unquoted on purpose: it is the pattern to expand.
      for f in "$dir"/$glob; do
        if [ -f "$f" ]; then
          printf '%s\n' "$f"
          return 0
        fi
      done
    done
  done
  return 0
}
