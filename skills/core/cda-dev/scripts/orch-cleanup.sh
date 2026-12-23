#!/usr/bin/env bash
# orch-cleanup.sh [--repo DIR] [--apply|--dry-run] [NAME...] -> cdamux run cleanup <same>
# Shim (ADR-033 decision 8), kept one release. cdamux: $CDAMUX_BIN, else PATH;
# missing: exit 2. Rules and output: `cdamux run cleanup --help`.
set -euo pipefail
die() { echo "orch-cleanup: $1" >&2; exit 2; }
bin="${CDAMUX_BIN:-cdamux}"
args=()
while [ $# -gt 0 ]; do
  case "$1" in
    --repo) [ $# -ge 2 ] || die "--repo needs a value"; args+=(--repo "$2"); shift ;;
    --apply|--dry-run|-h|--help) args+=("$1") ;;
    -*) die "unknown: $1" ;;
    *) args+=("$1") ;;
  esac
  shift
done
"$bin" help run 2>/dev/null | grep headless >/dev/null || die "cdamux not found or too old (install it or set CDAMUX_BIN)"
exec "$bin" run cleanup "${args[@]+"${args[@]}"}"
