#!/usr/bin/env bash
# orch-auto.sh [--repo DIR] [--dry-run] [--max-parallel N]
#   -> cdamux run --watch --once [--repo DIR] [--dry-run]   (N -> ORCH_MAX_PARALLEL)
# Shim (ADR-033 decision 8), kept one release. Needs ORCH_AGENT. cdamux: $CDAMUX_BIN,
# else PATH; missing: exit 2. Rules and env: `cdamux run --help`.
set -euo pipefail
die() { echo "orch-auto: $1" >&2; exit 2; }
bin="${CDAMUX_BIN:-cdamux}"
args=(--watch --once)
while [ $# -gt 0 ]; do
  case "$1" in
    --repo) [ $# -ge 2 ] || die "--repo needs a value"; args+=(--repo "$2"); shift ;;
    --max-parallel) [ $# -ge 2 ] || die "--max-parallel needs a value"; export ORCH_MAX_PARALLEL="$2"; shift ;;
    --dry-run) args+=(--dry-run) ;;
    -h|--help) args+=(--help) ;;
    *) die "unknown: $1" ;;
  esac
  shift
done
"$bin" help run 2>/dev/null | grep headless >/dev/null || die "cdamux not found or too old (install it or set CDAMUX_BIN)"
# The kit's board script, so a target repo's own copy is not picked first.
board="$(dirname "$0")/../../cda-kanban/scripts/foam-board.sh"
if [ -z "${ORCH_FOAM_BOARD:-${ORCH_GH_BOARD:-}}" ] && [ -f "$board" ]; then
  export ORCH_FOAM_BOARD="$(cd "$(dirname "$board")" && pwd)/foam-board.sh"
fi
exec "$bin" run "${args[@]}"
