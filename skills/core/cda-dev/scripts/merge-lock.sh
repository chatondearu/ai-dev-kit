#!/usr/bin/env bash
# merge-lock.sh --repo DIR merge PR     -> cdamux merge --repo DIR --allow-paths any PR
# merge-lock.sh --repo DIR -- CMD...    -> cdamux merge --repo DIR -- CMD...
# Shim (ADR-033 decision 8), kept one release. cdamux: $CDAMUX_BIN, else PATH;
# missing or too old: exit 2. Rules and env: `cdamux merge --help`.
set -euo pipefail
die() { echo "merge-lock: $1" >&2; exit 2; }
bin="${CDAMUX_BIN:-cdamux}"
repo=.
args=()
while [ $# -gt 0 ]; do
  case "$1" in
    --repo) [ $# -ge 2 ] || die "--repo needs a value"; repo="$2"; shift 2 ;;
    merge) [ -n "${2:-}" ] || die "need 'merge <pr>' or -- CMD"; args=(--allow-paths any "$2"); break ;;
    --) [ $# -ge 2 ] || die "need 'merge <pr>' or -- CMD"; args=("$@"); break ;;
    -h|--help) args=(--help); break ;;
    *) die "unknown option $1" ;;
  esac
done
[ "${#args[@]}" -gt 0 ] || die "need 'merge <pr>' or -- CMD"
command -v "$bin" >/dev/null 2>&1 || die "cdamux not found (install it or set CDAMUX_BIN)"
exec "$bin" merge --repo "$repo" "${args[@]}"
