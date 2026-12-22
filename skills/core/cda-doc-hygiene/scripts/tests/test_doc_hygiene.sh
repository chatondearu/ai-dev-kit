#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../../../../.." && pwd)"
SCRIPT="$ROOT/skills/core/cda-doc-hygiene/scripts/doc-hygiene.sh"
FAILS=0

assert_rc() {
  local want="$1"
  shift
  set +e
  "$@"
  local got=$?
  set -e
  if [ "$got" != "$want" ]; then
    echo "FAIL: expected exit $want got $got: $*" >&2
    FAILS=$((FAILS + 1))
  else
    echo "ok: $*"
  fi
}

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

mkdir -p "$TMP/good/foam/product" "$TMP/good/foam/prd" "$TMP/good/foam/plans"
printf '# index\n' >"$TMP/good/foam/index.md"
printf '# PRD-1\n[plan](../plans/PLAN-1-x.md) `foam/plans/PLAN-1-x.md`\n' >"$TMP/good/foam/prd/PRD-1-x.md"
printf '# PLAN-1\n' >"$TMP/good/foam/plans/PLAN-1-x.md"
printf '# layout\nActive: foam/plans/; archived: foam/archive/plans/\n' >"$TMP/good/foam/product/documentation-layout.md"

# ADR-025: a root prd/ or plans/ holding kit documents is misplaced.
mkdir -p "$TMP/legacy/plans"
printf '# PLAN-2\n' >"$TMP/legacy/plans/PLAN-2-x.md"

mkdir -p "$TMP/bad/foam/product" "$TMP/bad/docs/superpowers/specs"
printf '# index\n' >"$TMP/bad/foam/index.md"
printf '# oops\n' >"$TMP/bad/docs/superpowers/specs/x.md"

chmod +x "$SCRIPT"
bash -n "$SCRIPT"

assert_rc 0 bash "$SCRIPT" --check "$TMP/good"
assert_rc 1 bash "$SCRIPT" --check "$TMP/bad"
assert_rc 1 bash "$SCRIPT" --check "$TMP/legacy"

# ADR-016: a ready card needs `## Acceptance` or `## Done when`; other statuses are not linted.
C="$TMP/cards"
mkdir -p "$C/foam/board" "$C/foam/plans"
printf '# index\n' >"$C/foam/index.md"
card() { printf -- '---\nstatus: %s\npriority: P1\nupdated: 2026-01-01\n---\n\n## Goal\n\nx\n\n%s\n' "$2" "$3" >"$C/foam/board/$1.md"; }
card 1-acceptance ready '## Acceptance'
card 2-alias '"ready"' '## Done when'
card 3-backlog backlog '## Notes'
card _template ready '## Notes'
assert_rc 0 bash "$SCRIPT" --check "$C"
card 4-bare ready '## Acceptance criteria'
assert_rc 1 bash "$SCRIPT" --check "$C"
OUT="$(bash "$SCRIPT" --check "$C" 2>/dev/null || true)"
assert_rc 0 test "$(grep '^FAIL' <<<"$OUT")" = 'FAIL: ready card without `## Acceptance` or `## Done when`: foam/board/4-bare.md'
rm "$C/foam/board/4-bare.md"

# A plan with one slice is a warning, never a failure; two slices are silent.
printf '## Slices\n\n| Slice | Issue |\n| - | - |\n| 1 | #1 |\n\n## Tasks\n\n| 2 | x |\n' >"$C/foam/plans/PLAN-1-one.md"
printf '## Slices\n\n| Slice | Issue |\n| - | - |\n| 1 | #1 |\n| 2 | #2 |\n' >"$C/foam/plans/PLAN-2-two.md"
printf -- '- **Decision**: [[../decisions/ADR-001-x]]\n\n## Slices\n\n| Slice | Issue |\n| - | - |\n| 1 | #1 |\n' >"$C/foam/plans/PLAN-3-adr.md"
assert_rc 0 bash "$SCRIPT" --check "$C"
OUT="$(bash "$SCRIPT" --check "$C")"
assert_rc 0 grep -q 'optional ceremony: foam/plans/PLAN-1-one.md' <<<"$OUT"
assert_rc 1 grep -q 'PLAN-2-two' <<<"$OUT"
assert_rc 1 grep -q 'PLAN-3-adr' <<<"$OUT"

# --archive-done with a stub gh: closed plan moves and its links are rewritten (BSD sed safe).
A="$TMP/arch"
mkdir -p "$A/bin" "$A/repo/plans" "$A/repo/prd" "$A/repo/foam"
printf '#!/usr/bin/env bash\n[ "$1 $2" = "auth status" ] && exit 0\necho CLOSED\n' >"$A/bin/gh"
chmod +x "$A/bin/gh"
printf '# PLAN-5\n[[../prd/PRD-5-x|PRD-5]] [[../foam/index|i]] [p](../prd/PRD-5-x.md)\n' >"$A/repo/plans/PLAN-5-x.md"
git -C "$A/repo" init -q
git -C "$A/repo" remote add origin https://github.com/o/r.git
git -C "$A/repo" add -A
PATH="$A/bin:$PATH" assert_rc 0 bash "$SCRIPT" --archive-done "$A/repo"
ARCHIVED="$A/repo/foam/archive/plans/PLAN-5-x.md"
assert_rc 0 grep -qF '[[../../prd/PRD-5-x|PRD-5]] [[../../foam/index|i]] [p](../../prd/PRD-5-x.md)' "$ARCHIVED"
assert_rc 1 test -e "$ARCHIVED.bak"

# Same from foam/plans/: every ../ link gains one level.
F="$A/foamrepo"
mkdir -p "$F/foam/plans"
printf '# PLAN-6\n[[../prd/PRD-6-x|PRD-6]] [i](../index.md)\n' >"$F/foam/plans/PLAN-6-x.md"
git -C "$F" init -q
git -C "$F" remote add origin https://github.com/o/r.git
git -C "$F" add -A
PATH="$A/bin:$PATH" assert_rc 0 bash "$SCRIPT" --archive-done "$F"
assert_rc 0 grep -qF '[[../../prd/PRD-6-x|PRD-6]] [i](../../index.md)' "$F/foam/archive/plans/PLAN-6-x.md"

if [ "$FAILS" -gt 0 ]; then
  echo "FAILS=$FAILS" >&2
  exit 1
fi
echo "summary: all ok"
