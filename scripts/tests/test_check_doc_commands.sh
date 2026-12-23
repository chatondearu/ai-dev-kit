#!/usr/bin/env bash
# The docs command check (#768) accepts a real command and refuses an unknown one.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

check() {
  printf '```bash\n%s\n```\n' "$1" >"$tmp/page.md"
  node "$ROOT/scripts/check-doc-commands.mjs" "$tmp/page.md" >/dev/null 2>&1
}

check 'ORCH_GUARD=text cdamux run --repo /r --issue 1 # comment' || { echo "FAIL: real command refused" >&2; exit 1; }
for cmd in 'cdamux nope' 'cdamux run drian' 'cdamux run --no-such-flag' 'cdamux merge --repo /r 1 --allowpaths any'; do
  if check "$cmd"; then echo "FAIL: accepted: $cmd" >&2; exit 1; fi
done
echo "ok   check-doc-commands"
