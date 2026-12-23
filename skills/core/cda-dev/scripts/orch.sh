#!/usr/bin/env bash
# orch.sh --mode ready-pickup --issue N... | pr-fix --pr N | drain | intake | --gate-batch PR...
#   -> cdamux run --issue N... | run --mode pr-fix --pr N | run drain | run gate-batch PR...
# Shim (ADR-033 decision 8), one release. cdamux: $CDAMUX_BIN, else PATH; missing: exit 2. See `cdamux run --help`.
set -euo pipefail
die() { echo "orch: $1" >&2; exit 2; }
bin="${CDAMUX_BIN:-cdamux}"
mode=""; repo=(); args=(); prs=(); gate=0
while [ $# -gt 0 ]; do
  case "$1" in
    --mode) [ $# -ge 2 ] || die "--mode needs a value"; mode="$2"; shift ;;
    --repo) [ $# -ge 2 ] || die "--repo needs a value"; repo=(--repo "$2"); shift ;;
    --issue|--agent|--graph-plan) [ $# -ge 2 ] || die "$1 needs a value"; args+=("$1" "$2"); shift ;;
    --pr) [ $# -ge 2 ] || die "--pr needs a value"; u="${2%/}"; args+=(--pr "${u##*/}"); shift ;;
    --max-parallel) [ $# -ge 2 ] || die "$1 needs a value"; export ORCH_MAX_PARALLEL="$2"; shift ;;
    --max-iter) [ $# -ge 2 ] || die "$1 needs a value"; export ORCH_MAX_ITER="$2"; shift ;;
    --fail-fast|--force-clean|--dry-run|--sandbox|-h|--help) args+=("$1") ;;
    --no-progress|--no-graph) ;;
    --gate-batch) gate=1 ;;
    *) if [ "$gate" = 1 ]; then prs+=("$1"); else die "unknown option $1"; fi ;;
  esac
  shift
done
[ "$gate" = 0 ] || [ -z "$mode" ] || die "--gate-batch does not combine with --mode"
[ "$mode" != intake ] || { echo "intake bootstrap is skill-driven; after GO use ready-pickup with child issue numbers" >&2; exit 0; }
"$bin" help run 2>/dev/null | grep headless >/dev/null || die "cdamux not found or too old (install it or set CDAMUX_BIN)"
if [ "$gate" = 1 ]; then
  exec "$bin" run gate-batch "${repo[@]+"${repo[@]}"}" "${args[@]+"${args[@]}"}" "${prs[@]+"${prs[@]}"}"
fi
case "$mode" in
  ready-pickup) exec "$bin" run "${repo[@]+"${repo[@]}"}" "${args[@]+"${args[@]}"}" ;;
  pr-fix) exec "$bin" run --mode pr-fix "${repo[@]+"${repo[@]}"}" "${args[@]+"${args[@]}"}" ;;
  drain) for a in ${args[@]+"${args[@]}"}; do case "$a" in -h|--help) exec "$bin" run drain --help ;; --dry-run) ;; *) die "drain does not take $a" ;; esac; done
    [ -z "${args[*]-}" ] || { echo "drain: nothing to plan in --dry-run"; exit 0; }
    exec "$bin" run drain "${repo[@]+"${repo[@]}"}" ;;
  "") case " ${args[*]-} " in *" --help "*|*" -h "*) exec "$bin" run --help ;; esac
      die "need --mode ready-pickup|pr-fix|drain|intake or --gate-batch" ;;
  *) die "unknown mode $mode" ;;
esac
