#!/usr/bin/env bash
# Verify levels: worker=slice, pr, gate. A missing level falls back to the
# legacy verify command and never borrows another level.
set -euo pipefail
while read -r _ _ _fn; do
  case "$_fn" in orch_*|_orch_*) unset -f "$_fn" ;; esac
done < <(declare -F)
unset _fn
TROOT="$(cd "$(dirname "$0")" && pwd)"
SCRIPTS="$(cd "$TROOT/.." && pwd)"
# shellcheck source=helpers.sh
source "$TROOT/helpers.sh"
# shellcheck source=../lib/verify.sh
source "$TROOT/../lib/verify.sh"

TMP="$(mktemp -d)"
cleanup() { rm -rf "$TMP"; }
trap cleanup EXIT

D="$TMP/levels"
mkdir -p "$D"
cat >"$D/AGENTS.md" <<'EOF'
# Agents

**Verify (run before every PR):**

```bash
echo GATE_FENCE
```

- verify-slice: echo slice-cmd
verify-pr: echo pr-cmd
verify-gate: echo gate-cmd
verify: echo legacy-line
EOF

echo "# 1. each role returns its level; the fence does not win"
assert_eq "$(orch_resolve_verify "$D" worker)" "echo slice-cmd" "worker is verify-slice"
assert_eq "$(orch_resolve_verify "$D")" "echo slice-cmd" "default role is worker"
assert_eq "$(orch_resolve_verify "$D" pr)" "echo pr-cmd" "pr role is verify-pr"
assert_eq "$(orch_resolve_verify "$D" gate)" "echo gate-cmd" "gate role is verify-gate"
assert_eq "$(orch_resolve_verify "$D" pr-fix)" "echo slice-cmd" "pr-fix uses slice, not the gate"
assert_eq "$(ORCH_VERIFY='echo override' orch_resolve_verify "$D" gate)" "echo override" "ORCH_VERIFY overrides every role"

echo "# 2. a missing level falls back to legacy and does not borrow another"
mkdir -p "$TMP/partial"
cat >"$TMP/partial/AGENTS.md" <<'EOF'
## Verify
```bash
echo FENCE
```
verify-slice: echo only-slice
verify: echo legacy-line
EOF
assert_eq "$(orch_resolve_verify "$TMP/partial" worker)" "echo only-slice" "declared slice beats the fence"
assert_eq "$(orch_resolve_verify "$TMP/partial" gate)" "echo FENCE" "undeclared gate keeps the fence, not slice"
assert_eq "$(orch_resolve_verify "$TMP/partial" pr)" "echo FENCE" "undeclared pr keeps the fence, not slice"

mkdir -p "$TMP/gate-only"
printf 'verify-gate: echo gate-only\nverify: echo legacy-line\n' >"$TMP/gate-only/AGENTS.md"
assert_eq "$(orch_resolve_verify "$TMP/gate-only" worker)" "echo legacy-line" "worker does not run verify-gate"
assert_eq "$(orch_resolve_verify "$TMP/gate-only" gate)" "echo gate-only" "gate still reads verify-gate"

mkdir -p "$TMP/levels-only"
printf 'verify-slice: echo slice-only\nverify-gate: echo gate-only\n' >"$TMP/levels-only/AGENTS.md"
set +e
orch_resolve_verify "$TMP/levels-only" pr >/dev/null 2>&1
rc_pr=$?
set -e
assert_eq "$rc_pr" "1" "undeclared pr does not borrow slice or gate"

echo "# 3. lone verify: still resolves for every role"
mkdir -p "$TMP/legacy"
printf 'verify: echo only-line\n' >"$TMP/legacy/AGENTS.md"
assert_eq "$(orch_resolve_verify "$TMP/legacy" worker)" "echo only-line" "worker falls back to verify:"
assert_eq "$(orch_resolve_verify "$TMP/legacy" pr)" "echo only-line" "pr falls back to verify:"
assert_eq "$(orch_resolve_verify "$TMP/legacy" gate)" "echo only-line" "gate falls back to verify:"

echo "# 4. .cda/verify.toml; AGENTS.md wins on the same key"
mkdir -p "$TMP/toml/.cda"
cat >"$TMP/toml/.cda/verify.toml" <<'EOF'
# comment
slice = "echo toml-slice"
pr = 'echo toml-pr'
verify-gate = "echo toml-gate"
EOF
assert_eq "$(orch_resolve_verify "$TMP/toml" worker)" "echo toml-slice" "toml slice"
assert_eq "$(orch_resolve_verify "$TMP/toml" pr)" "echo toml-pr" "toml pr"
assert_eq "$(orch_resolve_verify "$TMP/toml" gate)" "echo toml-gate" "toml verify-gate key"
printf 'verify-slice: echo agents-slice\n' >"$TMP/toml/AGENTS.md"
assert_eq "$(orch_resolve_verify "$TMP/toml" worker)" "echo agents-slice" "AGENTS.md slice beats toml"
assert_eq "$(orch_resolve_verify "$TMP/toml" pr)" "echo toml-pr" "toml fills a level AGENTS.md omits"

echo "# 5. dry-run prints verify[worker] and verify[gate]"
printed="$(orch_print_verify "$D")"
assert_contains "$printed" "verify[worker]: echo slice-cmd" "print worker"
assert_contains "$printed" "verify[pr]: echo pr-cmd" "print pr"
assert_contains "$printed" "verify[gate]: echo gate-cmd" "print gate"
none="$(orch_print_verify "$TMP/levels-only")"
assert_contains "$none" "verify[pr]: (none)" "print (none) when that role has no command"

REPO="$TMP/dry"
mkdir -p "$REPO"
cat >"$REPO/AGENTS.md" <<'EOF'
verify-slice: echo dry-slice
verify-gate: echo dry-gate
EOF
set +e
dry="$(ORCH_AGENT=true ORCH_TMUX=0 bash "$SCRIPTS/orch.sh" --repo "$REPO" --mode ready-pickup --issue 1 --dry-run --no-progress 2>&1)"
dry_rc=$?
set -e
assert_eq "$dry_rc" "0" "dry-run exits 0"
assert_contains "$dry" "verify[worker]: echo dry-slice" "dry-run verify[worker]"
assert_contains "$dry" "verify[gate]: echo dry-gate" "dry-run verify[gate]"

echo "# 6. worker loop runs slice then pr, never gate"
# shellcheck source=../lib/agents.sh
source "$TROOT/../lib/agents.sh"
# shellcheck source=../lib/loop.sh
source "$TROOT/../lib/loop.sh"
# shellcheck source=../lib/graph.sh
source "$TROOT/../lib/graph.sh"
export ORCH_GRAPH=0 ORCH_GRAPH_VERIFY=0 ORCH_TMUX=0
FAKE="$TMP/fake"
mkdir -p "$FAKE"
STUB_BASH="$(command -v bash)"
cat >"$FAKE/claude" <<EOF
#!$STUB_BASH
exit 0
EOF
chmod +x "$FAKE/claude"
WT="$TMP/loop"
mkdir -p "$WT"
cat >"$WT/AGENTS.md" <<'EOF'
verify-slice: printf 'slice\n' >> verify-levels.log
verify-pr: printf 'pr\n' >> verify-levels.log
verify-gate: printf 'gate\n' >> verify-levels.log
EOF
PROMPT="$TMP/prompt.md"
printf 'fix\n' >"$PROMPT"
set +e
loop_out="$(PATH="$FAKE:$PATH" ORCH_AGENT=claude ORCH_ROLE=pr-fix ORCH_MAX_ITER=1 \
  ORCH_REPO="$WT" ORCH_GRAPH=0 ORCH_GRAPH_VERIFY=0 orch_loop_worker "$WT" "$PROMPT" 2>&1)"
loop_rc=$?
set -e
assert_eq "$loop_rc" "0" "loop exits 0 after slice and pr"
assert_eq "$(cat "$WT/verify-levels.log")" "$(printf 'slice\npr\n')" "loop order is slice then pr, not gate"
if [[ "$loop_out" == *gate* ]]; then
  FAILS=$((FAILS + 1))
  printf 'FAIL loop output must not mention the gate command\n' >&2
else
  PASSES=$((PASSES + 1))
fi

WT2="$TMP/loop-legacy"
mkdir -p "$WT2"
printf '%s\n' 'verify: printf legacy >> verify-levels.log' >"$WT2/AGENTS.md"
set +e
PATH="$FAKE:$PATH" ORCH_AGENT=claude ORCH_MAX_ITER=1 ORCH_REPO="$WT2" \
  ORCH_GRAPH=0 ORCH_GRAPH_VERIFY=0 \
  orch_loop_worker "$WT2" "$PROMPT" >/dev/null 2>&1
set -e
assert_eq "$(cat "$WT2/verify-levels.log")" "legacy" "undeclared pr does not run the legacy command twice"

WT3="$TMP/loop-slice-fail"
mkdir -p "$WT3"
cat >"$WT3/AGENTS.md" <<'EOF'
verify-slice: false
verify-pr: printf 'pr\n' >> verify-levels.log
EOF
set +e
PATH="$FAKE:$PATH" ORCH_AGENT=claude ORCH_MAX_ITER=1 ORCH_REPO="$WT3" \
  ORCH_GRAPH=0 ORCH_GRAPH_VERIFY=0 \
  orch_loop_worker "$WT3" "$PROMPT" >/dev/null 2>&1
set -e
if [ -e "$WT3/verify-levels.log" ]; then
  FAILS=$((FAILS + 1))
  printf 'FAIL pr must not run when slice fails\n' >&2
else
  PASSES=$((PASSES + 1))
fi

echo "# 7. merge path passes the gate role; docs and template name the lines"
assert_contains "$(grep -F 'orch_run_verify' "$SCRIPTS/lib/meta.sh")" 'orch_run_verify "$wt" gate' "merge re-verify is gate"
tpl="$TROOT/../../../cda-agents/templates/AGENTS.base.md"
assert_contains "$(cat "$tpl")" "verify-slice:" "template has verify-slice"
assert_contains "$(cat "$tpl")" "verify-pr:" "template has verify-pr"
assert_contains "$(cat "$tpl")" "verify-gate:" "template has verify-gate"
doc="$TROOT/../../../../../doc/orchestration.md"
assert_contains "$(cat "$doc")" "verify[worker]:" "orchestration.md documents the dry-run line"
assert_contains "$(cat "$doc")" "verify[gate]:" "orchestration.md documents verify[gate]"

summary
