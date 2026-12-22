#!/usr/bin/env bash
# ADR-006: fenced Verify block > verify: line; fail-closed when no verify command.
# The ready-pickup review gate runs in `cdamux run` now (#950); see run_cli.rs.
set -euo pipefail
TROOT="$(cd "$(dirname "$0")" && pwd)"
source "$TROOT/helpers.sh"
source "$TROOT/../lib/verify.sh"
source "$TROOT/../lib/worktree.sh"

TMP="$(cd "$(mktemp -d)" && pwd -P)" # physical path: macOS /var -> /private/var
cleanup() { rm -rf "$TMP"; }
trap cleanup EXIT

echo "# 1. fenced Verify block wins over a trailing verify: line"
A="$TMP/agents"; mkdir -p "$A"
cat >"$A/AGENTS.md" <<'EOF'
# Agent guide

**Verify (run before every PR):**

```bash
bash tests/a.sh
bash tests/b.sh
```

verify: echo shadow-line
EOF
cmd="$(orch_resolve_verify "$A")"
assert_eq "$cmd" "$(printf 'bash tests/a.sh\nbash tests/b.sh')" "bold Verify block wins, keeps every line"

cat >"$A/AGENTS.md" <<'EOF'
## Verify
```bash
for t in tests/*.sh; do bash "$t"; done
```
verify: echo shadow-line
EOF
assert_eq "$(orch_resolve_verify "$A")" 'for t in tests/*.sh; do bash "$t"; done' "heading Verify block wins"

printf 'verify: echo only-line\n' >"$A/AGENTS.md"
assert_eq "$(orch_resolve_verify "$A")" "echo only-line" "verify: line still works without a block"

echo "# 1b. multi-line block fails on its first failing command (set -e)"
printf '## Verify\n```bash\nfalse\necho reached\n```\n' >"$A/AGENTS.md"
set +e
out_block="$(orch_run_verify "$A" 2>&1)"
rc_block=$?
set -e
assert_eq "$rc_block" "1" "block verify exits nonzero on first failure"
if [[ "$out_block" == *reached* ]]; then
  FAILS=$((FAILS + 1)); printf 'FAIL set -e must stop the block after false\n' >&2
else
  PASSES=$((PASSES + 1))
fi

echo "# 1c. same through the heavy-lock path, from an errexit-exempt caller"
rc_heavy=0
out_heavy="$(source "$TROOT/../lib/heavy-lock.sh"; orch_run_verify "$A" 2>&1)" || rc_heavy=$?
assert_eq "$rc_heavy" "1" "heavy-lock path: block verify exits nonzero on first failure"
assert_eq "$out_heavy" "" "heavy-lock path: nothing runs after false"

echo "# 2. no verify command -> resolve fails; allow-no-verify -> true"
E="$TMP/empty"; mkdir -p "$E"
set +e
out_none="$(orch_resolve_verify "$E" 2>&1)"
rc_none=$?
set -e
assert_eq "$rc_none" "1" "resolve fails with no heuristic match"
assert_contains "$out_none" "orch: allow-no-verify" "failure names the escape hatch"
set +e
orch_run_verify "$E" >/dev/null 2>&1
rc_run_none=$?
set -e
assert_eq "$rc_run_none" "1" "run_verify is not green when resolve fails"
assert_eq "$(ORCH_ALLOW_NO_VERIFY=1 orch_resolve_verify "$E" 2>/dev/null)" "true" "allow-no-verify keeps true"
assert_eq "$(ORCH_VERIFY="make check" orch_resolve_verify "$E" 2>/dev/null)" "make check" "ORCH_VERIFY overrides resolution"

summary
