#!/usr/bin/env bash
# headless.sh [--repo DIR] --prompt TEXT|--prompt-file FILE [--agent CMD] [--max-iter N] [--dry-run]
#   -> cdamux run --mode headless <same>   (--sandbox is refused by cdamux, exit 2)
# Shim (ADR-033 decision 8), kept one release. cdamux: $CDAMUX_BIN, else PATH;
# missing: exit 2. Rules and env: `cdamux run --help`.
set -euo pipefail
die() { echo "headless: $1" >&2; exit 2; }
bin="${CDAMUX_BIN:-cdamux}"
args=(--mode headless)
while [ $# -gt 0 ]; do
  case "$1" in
    --repo|--prompt|--prompt-file|--agent|--max-iter)
      [ $# -ge 2 ] || die "$1 needs a value"; args+=("$1" "$2"); shift ;;
    --sandbox|--dry-run|-h|--help) args+=("$1") ;;
    *) die "unknown: $1" ;;
  esac
  shift
done
"$bin" help run 2>/dev/null | grep headless >/dev/null || die "cdamux not found or too old (install it or set CDAMUX_BIN)"
exec "$bin" run "${args[@]}"
