#!/usr/bin/env bash
# init.sh scaffolds foam without the retired feature catalog (#765).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../../../../.." && pwd)"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

git init -q "$TMP/repo"
bash "$ROOT/skills/core/cda-foam/scripts/init.sh" "$TMP/repo" >/dev/null

[ -f "$TMP/repo/foam/index.md" ] || { echo "FAIL: no foam/index.md" >&2; exit 1; }
[ ! -e "$TMP/repo/foam/features" ] || { echo "FAIL: foam/features scaffolded" >&2; exit 1; }
if grep -rn -e 'features/' -e 'import-kanban' "$TMP/repo"; then
  echo "FAIL: scaffold still mentions the feature catalog" >&2
  exit 1
fi
echo "OK test_init"
