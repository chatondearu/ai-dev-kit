#!/usr/bin/env bash
# headless.sh [--repo DIR] --prompt TEXT|--prompt-file FILE [--agent CMD] [--max-iter N] [--dry-run]
#   -> cdamux run --mode headless <same>   (--sandbox is refused by cdamux, exit 2)
# Shim (ADR-033 decision 8), kept one release. cdamux: $CDAMUX_BIN, else PATH;
# missing or too old: exit 2. Rules and env: `cdamux run --help`.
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
command -v "$bin" >/dev/null 2>&1 || die "cdamux not found (install it or set CDAMUX_BIN)"
exec "$bin" run "${args[@]}"
