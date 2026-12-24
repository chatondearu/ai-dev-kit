#!/usr/bin/env bash
# check-final-layout.sh passes on a clean fixture and fails on each violation (#770).
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT="$PWD"
tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"' EXIT
export CDAMUX_HOME="$tmp/home"
fail() { echo "FAIL: $*" >&2; exit 1; }

repo="$tmp/repo"
mkdir -p "$repo"/{claude,skills/core/demo,foam/board,foam/plans}
git -C "$repo" init -q
echo 'Use cdamux.' >"$repo/AGENTS.md"
echo 'Use cdamux.' >"$repo/claude/CLAUDE.md"
echo 'demo' >"$repo/skills/core/demo/SKILL.md"
# shellcheck disable=SC2016
echo '| **core** | `core/` | `demo` |' >"$repo/skills/README.md"
card() { printf -- '---\ntitle: a\nstatus: %s\npriority: P2\nupdated: 2026-01-01\ngithub_issue: 1\n---\n' "$1" >"$repo/foam/board/1-a.md"; }
card ready
printf -- '# PLAN-1\n\n- **GitHub**: #1\n' >"$repo/foam/plans/PLAN-1-a.md"

run() { git -C "$repo" add -A; bash "$ROOT/scripts/check-final-layout.sh" "$repo" >"$tmp/out" 2>&1; }
expect() { ! run || fail "passed with: $1"; grep -q "$1" "$tmp/out" || { cat "$tmp/out" >&2; fail "no '$1'"; }; }

run || { cat "$tmp/out" >&2; fail "clean fixture"; }

for ref in skills/core/cda-dev/scripts/x.sh skills/core/cda-graph/scripts/x.sh \
  scripts/orch.sh scripts/merge-lock.sh scripts/import-kanban.sh cda-orch-auto.timer; do
  echo "bash $ref" >"$repo/README.md"
  expect 'deleted path'
done
rm "$repo/README.md"

for f in AGENTS.md claude/CLAUDE.md; do
  echo 'Run orch.sh.' >>"$repo/$f"
  expect 'removed script named'; echo 'Use cdamux.' >"$repo/$f"
done

mkdir -p "$repo/skills/core/extra"; echo x >"$repo/skills/core/extra/SKILL.md"
expect 'differs from skills/'; rm -r "$repo/skills/core/extra"

mkdir "$repo/foam/features"
expect 'foam/features/ exists'; rmdir "$repo/foam/features"

card done
expect 'finished plan'

echo "ok check final layout"
