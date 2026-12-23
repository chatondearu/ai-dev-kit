#!/usr/bin/env bash
# orch-lock-retry.sh <orch.sh argv>          -> cdamux run --queue <argv>
# orch-lock-retry.sh --drain JOB --repo DIR  -> cdamux run drain --job JOB --repo DIR
# Shim (ADR-033 decision 8), kept one release. cdamux: $CDAMUX_BIN, else PATH;
# missing: exit 2. Queue rules and env: `cdamux run --help`.
set -euo pipefail
die() { echo "orch-lock-retry: $1" >&2; exit 2; }
bin="${CDAMUX_BIN:-cdamux}"
drain=()
args=(--queue)
if [ "${1:-}" = --drain ]; then
  [ $# -ge 2 ] || die "--drain needs a job id"
  drain=(drain --job "$2"); shift 2; args=()
fi
while [ $# -gt 0 ]; do
  case "$1" in
    # ready-pickup is `cdamux run` without --mode (--mode takes pr-fix|headless only).
    --mode) [ $# -ge 2 ] || die "$1 needs a value"; [ "$2" = ready-pickup ] || args+=("$1" "$2"); shift ;;
    # Env and PR number as in orch.sh: a queued job carries ORCH_MAX_ITER, not argv.
    --max-iter) [ $# -ge 2 ] || die "$1 needs a value"; export ORCH_MAX_ITER="$2"; shift ;;
    --pr) [ $# -ge 2 ] || die "$1 needs a value"; u="${2%/}"; args+=(--pr "${u##*/}"); shift ;;
    --repo|--issue|--agent|--max-parallel|--graph-plan)
      [ $# -ge 2 ] || die "$1 needs a value"; args+=("$1" "$2"); shift ;;
    --fail-fast|--force-clean|--dry-run|--sandbox|-h|--help) args+=("$1") ;;
    --no-progress|--no-graph) ;; # accepted and dropped: cdamux has no such switch
    *) die "unknown option $1" ;;
  esac
  shift
done
"$bin" help run 2>/dev/null | grep headless >/dev/null || die "cdamux not found or too old (install it or set CDAMUX_BIN)"
exec "$bin" run "${drain[@]+"${drain[@]}"}" "${args[@]+"${args[@]}"}"
