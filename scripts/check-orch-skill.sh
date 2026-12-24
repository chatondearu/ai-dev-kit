#!/usr/bin/env bash
# The orchestrator skill body stays small; the rest is read on demand (#769).
set -euo pipefail
dir="${1:-$(cd "$(dirname "$0")/.." && pwd)/skills/core/cda-orchestrator}"
body="$dir/SKILL.md"
size="$(wc -c < "$body")"
[ "$size" -le 8192 ] || { echo "$body is $size bytes, over 8192" >&2; exit 1; }
for ref in "$dir"/references/*.md; do
  grep -qF "](references/${ref##*/})" "$body" || { echo "$body does not link references/${ref##*/}" >&2; exit 1; }
done
while IFS= read -r ref; do
  [ -f "$dir/$ref" ] || { echo "$body links a missing $ref" >&2; exit 1; }
done < <(grep -o 'references/[a-z-]*\.md' "$body" | sort -u)
