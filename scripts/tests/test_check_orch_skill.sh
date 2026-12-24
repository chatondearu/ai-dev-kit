#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
check="$ROOT/scripts/check-orch-skill.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/references"
echo ref > "$tmp/references/a.md"
link='[a](references/a.md)'

fails() {
  if bash "$check" "$tmp" 2>/dev/null; then echo "FAIL: $1 passed" >&2; exit 1; fi
}

echo "$link" > "$tmp/SKILL.md"
bash "$check" "$tmp"
printf '%s\n%09000d\n' "$link" 0 > "$tmp/SKILL.md"
fails "9 KB body"
echo body > "$tmp/SKILL.md"
fails "unlinked reference"
echo "$link [b](references/b.md)" > "$tmp/SKILL.md"
fails "link to a missing reference"
bash "$check"
echo "ok   check-orch-skill"
