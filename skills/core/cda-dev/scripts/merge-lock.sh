#!/usr/bin/env bash
# merge-lock.sh --repo DIR merge PR     -> cdamux merge --repo DIR --allow-paths any PR
# merge-lock.sh --repo DIR -- CMD...    -> cdamux merge --repo DIR -- CMD...
# Shim (ADR-033 decision 8), kept one release. cdamux: $CDAMUX_BIN, else PATH;
# missing: exit 2. Rules and env: `cdamux merge --help`.
set -euo pipefail
die() { echo "merge-lock: $1" >&2; exit 2; }
bin="${CDAMUX_BIN:-cdamux}"
repo=.
args=()
while [ $# -gt 0 ]; do
  case "$1" in
    --repo) [ $# -ge 2 ] || die "--repo needs a value"; repo="$2"; shift 2 ;;
    merge) [ -n "${2:-}" ] || die "need 'merge <pr>' or -- CMD"; u="${2%/}"; args=(--allow-paths any "${u##*/}"); break ;;
    --) [ $# -ge 2 ] || die "need 'merge <pr>' or -- CMD"; args=("$@"); break ;;
    -h|--help) args=(--help); break ;;
    *) die "unknown option $1" ;;
  esac
done
[ "${#args[@]}" -gt 0 ] || die "need 'merge <pr>' or -- CMD"
"$bin" help merge 2>/dev/null | grep allow-paths >/dev/null || die "cdamux not found or too old (install it or set CDAMUX_BIN)"
exec "$bin" merge --repo "$repo" "${args[@]}"
