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
  "$R/.cursor/rules" "$R/doc" "$R/ci"
git -C "$R" init -q
printf '# PRD-1\n[adr](../foam/decisions/ADR-1.md#why) [[../foam/decisions/ADR-1|A]] [p](../plans/PLAN-1-x.md)\n[doc](../doc/a.md) [web](https://x.test/prd/y)\n' >"$R/prd/PRD-1-x.md"
printf '# PLAN-1\n[[../prd/PRD-1-x|PRD-1]] [adr](../foam/decisions/ADR-1.md)\n[ref]: ../doc/a.md\n' >"$R/plans/PLAN-1-x.md"
printf '{}\n' >"$R/plans/graph/g.json"
printf '# ADR-1\n[prd](../../prd/PRD-1-x.md) [[../../plans/PLAN-1-x]]\n' >"$R/foam/decisions/ADR-1.md"
# Five trailing spaces: a shorter link must keep the same pipe columns.
IDX_PAD='| [[../prd/PRD-1-x\|P]]     | [[../plans/PLAN-1-x\|Q]]     | pad |'
printf '| [[../prd/PRD-1-x\\|P]] | [[plans/PLAN-1-x]] | [[PRD-1-x]] |\n%s\n' "$IDX_PAD" >"$R/foam/index.md"
printf '# old\n[[../../../prd/PRD-1-x]]\n' >"$R/foam/archive/plans/PLAN-0-y.md"
printf '# already new\n' >"$R/foam/prd/PRD-2-z.md"
AG_PRD='| `prd/`            | docs |'
AG_PLANS='| `plans/`          | docs |'
# Two trailing spaces, and `foam/` is longer than that: keep one space, do not glue the pipe.
AG_SHORT='| `prd/`  | x |'
printf 'PRDs: `prd/PRD-<n>-*.md`, plans: `plans/`. prd/plans/doc, foam/archive/plans/.\n[plans/](plans/) [one](./prd/PRD-1-x.md)\n%s\n%s\n%s\n' \
  "$AG_PRD" "$AG_PLANS" "$AG_SHORT" >"$R/AGENTS.md"
printf '[p](prd/PRD-1-x.md "t") text prd/ stays\n' >"$R/README.md"
printf 'Use `prd/` and [[../../prd/PRD-1-x]].\n' >"$R/.cursor/rules/m.mdc"
printf 'doc\n[p](../prd/PRD-1-x.md)\n' >"$R/doc/a.md"
cat >"$R/foam/README.md" <<'EOF'
```
foam/           # graph
  decisions/
  prd/          # docs
  plans/        # plans
```
See `prd/template.md` for the shape.
EOF
printf -- '- ADRs: [[../foam/decisions/ADR-XXX-...|ADR-XXX]]\n- Product: [[../foam/product/...|...]]\n' >"$R/prd/template.md"
printf '| [[../foam/decisions/ADR-001-...|ADR-001]] | notes |\n' >"$R/plans/template.md"
printf '[[../foam/decisions/ADR-XXX-...|ADR]]\n' >"$R/prd/DESIGN.md"
printf '[p](prd/PRD-1-x.md)\n[no](../foam/decisions/NOPE.md)\n' >"$R/DESIGN.md"
printf '[p](../prd/PRD-1-x.md)\n' >"$R/ci/pipeline.yml"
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
case "$out" in *'check by hand'*'doc/a.md'*) fail "doc/a.md was left for a hand check" ;; esac
case "$out" in *'check by hand'*'ci/pipeline.yml'*) ;; *) fail "yml link not reported: $out" ;; esac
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
has "$R/foam/README.md" '  prd/          # docs'
has "$R/foam/README.md" '  plans/        # plans'
has "$R/foam/README.md" 'See `foam/prd/template.md`'
if grep -qF '  foam/prd/' "$R/foam/README.md" || grep -qF '  foam/plans/' "$R/foam/README.md"; then
  fail 'foam/ tree entries were prefixed twice'
fi
has "$R/foam/prd/template.md" '[[../decisions/ADR-XXX-...|ADR-XXX]]'
has "$R/foam/prd/template.md" '[[../product/...|...]]'
if grep -qF '../foam/' "$R/foam/prd/template.md"; then fail 'prd template still has ../foam/'; fi
has "$R/foam/plans/template.md" '[[../decisions/ADR-001-...|ADR-001]]'
if grep -qF '../foam/' "$R/foam/plans/template.md"; then fail 'plan template still has ../foam/'; fi
has "$R/foam/prd/DESIGN.md" '[[../decisions/ADR-XXX-...|ADR]]'
if grep -qF '../foam/' "$R/foam/prd/DESIGN.md"; then fail 'DESIGN under prd still has ../foam/'; fi
has "$R/DESIGN.md" '[p](foam/prd/PRD-1-x.md)'
has "$R/DESIGN.md" '[no](../foam/decisions/NOPE.md)'
has "$R/doc/a.md" '[p](../foam/prd/PRD-1-x.md)'
# Unescaped pipe columns. A single syntactic space is not padding.
# ENVIRON, not -v: awk -v treats \| as an escaped pipe.
row_pipes() {
  S="$1" awk 'BEGIN {
    s = ENVIRON["S"]
    for (i = 1; i <= length(s); i++) {
      c = substr(s, i, 1)
      if (c == "\\") { i++; continue }
      if (c == "|") printf "%d ", i
    }
    printf "\n"
  }'
}
same_pipes() {
  got="$(grep -F "$2" "$1" || true)"
  got="$(printf '%s\n' "$got" | awk '/^\|/ { print }')"
  [ -n "$got" ] || { fail "$1 lacks row: $2"; return; }
  [ "$(row_pipes "$3")" = "$(row_pipes "$got")" ] || fail "$1 pipes moved: [$got]"
}
same_pipes "$R/foam/index.md" '[[plans/PLAN-1-x\|Q]]' "$IDX_PAD"
prd_row="$(grep -F '`foam/prd/`' "$R/AGENTS.md" | grep -F 'docs' || true)"
[ "$(row_pipes "$AG_PRD")" = "$(row_pipes "$prd_row")" ] || fail "prd pipes moved: [$prd_row]"
same_pipes "$R/AGENTS.md" '`foam/plans/`' "$AG_PLANS"
has "$R/AGENTS.md" '| `foam/prd/` | x |'

# Second run: nothing left.
git -C "$R" commit -qm migrated
out="$(bash "$SCRIPT" "$R")" || fail "second run exit $?"
case "$out" in *'nothing to migrate'*) ;; *) fail "second run: $out" ;; esac

[ "$FAILS" = 0 ] || { echo "FAILS=$FAILS" >&2; exit 1; }
echo 'ok: test_migrate_layout'
