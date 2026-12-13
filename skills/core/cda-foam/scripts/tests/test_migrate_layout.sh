#!/usr/bin/env bash
# migrate-layout.sh on a temp git repo: dry run, moves, link rewrites, refusals.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../../../../.." && pwd)"
SCRIPT="$ROOT/skills/core/cda-foam/scripts/migrate-layout.sh"
T="$(mktemp -d)"
trap 'rm -rf "$T"' EXIT
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1

FAILS=0
fail() { printf 'FAIL: %s\n' "$1" >&2; FAILS=$((FAILS + 1)); }
has() { grep -qF -- "$2" "$1" || fail "$1 lacks: $2"; }

R="$T/repo"
mkdir -p "$R/prd" "$R/plans/graph" "$R/foam/decisions" "$R/foam/archive/plans" "$R/foam/prd" \
  "$R/.cursor/rules" "$R/doc"
git -C "$R" init -q
printf '# PRD-1\n[adr](../foam/decisions/ADR-1.md#why) [[../foam/decisions/ADR-1|A]] [p](../plans/PLAN-1-x.md)\n[doc](../doc/a.md) [web](https://x.test/prd/y)\n' >"$R/prd/PRD-1-x.md"
printf '# PLAN-1\n[[../prd/PRD-1-x|PRD-1]] [adr](../foam/decisions/ADR-1.md)\n[ref]: ../doc/a.md\n' >"$R/plans/PLAN-1-x.md"
printf '{}\n' >"$R/plans/graph/g.json"
printf '# ADR-1\n[prd](../../prd/PRD-1-x.md) [[../../plans/PLAN-1-x]]\n' >"$R/foam/decisions/ADR-1.md"
printf '| [[../prd/PRD-1-x\\|P]] | [[plans/PLAN-1-x]] | [[PRD-1-x]] |\n' >"$R/foam/index.md"
printf '# old\n[[../../../prd/PRD-1-x]]\n' >"$R/foam/archive/plans/PLAN-0-y.md"
printf '# already new\n' >"$R/foam/prd/PRD-2-z.md"
printf 'PRDs: `prd/PRD-<n>-*.md`, plans: `plans/`. prd/plans/doc, foam/archive/plans/.\n[plans/](plans/) [one](./prd/PRD-1-x.md)' >"$R/AGENTS.md"
printf '[p](prd/PRD-1-x.md "t") text prd/ stays\n' >"$R/README.md"
printf 'Use `prd/` and [[../../prd/PRD-1-x]].\n' >"$R/.cursor/rules/m.mdc"
printf 'doc\n[p](../prd/PRD-1-x.md)\n' >"$R/doc/a.md"
git -C "$R" add -A
git -C "$R" commit -qm init
HEAD0="$(git -C "$R" rev-parse HEAD)"

# Dry run: a plan, no change.
out="$(bash "$SCRIPT" "$R" --dry-run)" || fail "dry run exit $?"
case "$out" in *'would move    prd/PRD-1-x.md -> foam/prd/PRD-1-x.md'*) ;; *) fail "dry run lists no move: $out" ;; esac
case "$out" in *'would rewrite AGENTS.md'*) ;; *) fail "dry run lists no rewrite" ;; esac
[ -z "$(git -C "$R" status --porcelain)" ] || fail 'dry run changed the tree'

# Dirty tree: refused.
echo x >"$R/untracked"
bash "$SCRIPT" "$R" >/dev/null 2>&1 && fail 'dirty tree accepted'
rm "$R/untracked"
[ -f "$R/prd/PRD-1-x.md" ] || fail 'refused run moved files'

# Name clash: refused, nothing moved.
printf 'other\n' >"$R/foam/prd/PRD-1-x.md"
git -C "$R" add -A
git -C "$R" commit -qm clash
out="$(bash "$SCRIPT" "$R" 2>&1)" && fail 'clash accepted'
case "$out" in *'name clash'*'prd/PRD-1-x.md'*) ;; *) fail "clash not reported: $out" ;; esac
[ -f "$R/plans/PLAN-1-x.md" ] && [ -z "$(git -C "$R" status --porcelain)" ] || fail 'clash run changed the tree'
git -C "$R" reset -q --hard "$HEAD0"

# Real run.
out="$(bash "$SCRIPT" "$R")" || fail "run exit $?"
case "$out" in *'check by hand'*'doc/a.md'*) ;; *) fail "doc/ link not reported: $out" ;; esac
[ ! -e "$R/prd" ] && [ ! -e "$R/plans" ] || fail 'old dirs remain'
[ -f "$R/foam/prd/PRD-2-z.md" ] && [ -f "$R/foam/plans/graph/g.json" ] || fail 'merge lost a file'
[ "$(git -C "$R" rev-parse HEAD)" = "$HEAD0" ] || fail 'the script committed'
git -C "$R" diff --quiet || fail 'rewrites left unstaged'
has "$R/foam/prd/PRD-1-x.md" '[adr](../decisions/ADR-1.md#why) [[../decisions/ADR-1|A]] [p](../plans/PLAN-1-x.md)'
has "$R/foam/prd/PRD-1-x.md" '[doc](../../doc/a.md) [web](https://x.test/prd/y)'
has "$R/foam/plans/PLAN-1-x.md" '[[../prd/PRD-1-x|PRD-1]] [adr](../decisions/ADR-1.md)'
has "$R/foam/plans/PLAN-1-x.md" '[ref]: ../../doc/a.md'
has "$R/foam/decisions/ADR-1.md" '[prd](../prd/PRD-1-x.md) [[../plans/PLAN-1-x]]'
has "$R/foam/index.md" '| [[prd/PRD-1-x\|P]] | [[plans/PLAN-1-x]] | [[PRD-1-x]] |'
has "$R/foam/archive/plans/PLAN-0-y.md" '[[../../prd/PRD-1-x]]'
has "$R/AGENTS.md" 'PRDs: `foam/prd/PRD-<n>-*.md`, plans: `foam/plans/`. prd/plans/doc, foam/archive/plans/.'
has "$R/AGENTS.md" '[foam/plans/](foam/plans/) [one](foam/prd/PRD-1-x.md)'
has "$R/README.md" '[p](foam/prd/PRD-1-x.md "t") text prd/ stays'
has "$R/.cursor/rules/m.mdc" 'Use `foam/prd/` and [[../../foam/prd/PRD-1-x]].'

# Second run: nothing left.
git -C "$R" commit -qm migrated
out="$(bash "$SCRIPT" "$R")" || fail "second run exit $?"
case "$out" in *'nothing to migrate'*) ;; *) fail "second run: $out" ;; esac

[ "$FAILS" = 0 ] || { echo "FAILS=$FAILS" >&2; exit 1; }
echo 'ok: test_migrate_layout'
