#!/usr/bin/env bash
# shellcheck shell=bash
# Source-only. Where PRDs and plans are read from (ADR-025): foam/<kind>/ only.
# A root <kind>/ is the old layout (scripts/migrate-layout.sh). New files go to foam/<kind>/.
# The orch_ prefix is required: the bash harness only exports orch_* functions to its workers.

# orch_layout_find <prd|plans> <glob> <root>... : print the first match under
# foam/<kind>/ of a root before the next root. Prints nothing (still 0) when there is none.
orch_layout_find() {
  local kind="$1" glob="$2" root f
  shift 2
  for root in "$@"; do
    # $glob is unquoted on purpose: it is the pattern to expand.
    for f in "$root/foam/$kind"/$glob; do
      if [ -f "$f" ]; then
        printf '%s\n' "$f"
        return 0
      fi
    done
  done
  return 0
}
