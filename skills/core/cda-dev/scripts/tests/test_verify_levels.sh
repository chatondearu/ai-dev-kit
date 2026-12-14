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

echo "# 7. untrusted: template slice is allowed; a free-form slice does not hide verify.sh"
U="$TMP/untrusted"
mkdir -p "$U/scripts"
printf 'printf check-ran > ran.log\nexit 0\n' >"$U/scripts/check.sh"
printf 'printf verify-ran > ran.log\nexit 0\n' >"$U/scripts/verify.sh"
cat >"$U/AGENTS.md" <<'EOF'
verify-slice: bash scripts/check.sh
verify: bash scripts/verify.sh
EOF
set +e
ORCH_VERIFY_TRUST=untrusted orch_run_verify "$U" worker >/dev/null 2>&1
rc_tpl=$?
set -e
assert_eq "$rc_tpl" "0" "untrusted allows template verify-slice bash scripts/check.sh"
assert_eq "$(cat "$U/ran.log")" "check-ran" "template slice runs, legacy verify.sh does not"
if _orch_verify_is_allowed "bash scripts/check.sh"; then
  PASSES=$((PASSES + 1))
else
  FAILS=$((FAILS + 1))
  printf 'FAIL allowlist must include bash scripts/check.sh\n' >&2
fi

U2="$TMP/untrusted-free"
mkdir -p "$U2/scripts"
printf 'printf verify-ran > ran.log\nexit 0\n' >"$U2/scripts/verify.sh"
cat >"$U2/AGENTS.md" <<'EOF'
verify-slice: printf 'pwned\n' >> pwned.log
verify: bash scripts/verify.sh
EOF
assert_eq "$(ORCH_VERIFY_TRUST=untrusted orch_resolve_verify "$U2" worker)" "bash scripts/verify.sh" "free-form slice falls through to allowlisted verify:"
set +e
ORCH_VERIFY_TRUST=untrusted orch_run_verify "$U2" worker >/dev/null 2>&1
rc_free=$?
set -e
assert_eq "$rc_free" "0" "untrusted runs the allowlisted legacy command"
assert_eq "$(cat "$U2/ran.log")" "verify-ran" "legacy verify.sh ran"
if [ -e "$U2/pwned.log" ]; then
  FAILS=$((FAILS + 1))
  printf 'FAIL free-form slice must not run\n' >&2
else
  PASSES=$((PASSES + 1))
fi
assert_eq "$(orch_resolve_verify "$U2" worker)" "printf 'pwned\n' >> pwned.log" "trusted still keeps the free-form slice"

U3="$TMP/untrusted-both"
mkdir -p "$U3"
printf '%s\n' "verify-slice: printf 'pwned\n' >> pwned.log" "verify: printf 'also\n' >> pwned.log" >"$U3/AGENTS.md"
set +e
ORCH_VERIFY_TRUST=untrusted orch_run_verify "$U3" worker >/dev/null 2>&1
rc_both=$?
set -e
assert_eq "$rc_both" "1" "untrusted still refuses when the legacy command is not allowlisted"
if [ -e "$U3/pwned.log" ]; then
  FAILS=$((FAILS + 1))
  printf 'FAIL refused verify must not run\n' >&2
else
  PASSES=$((PASSES + 1))
fi

echo "# 8. ready-pickup runs verify-gate once on an up-to-date product diff"
# No origin, so the branch is not behind. AGENTS.md is outside the ADR-016
# allowlist, so meta-merge skips. The gate command records that .orch/verify.log
# did not grow and did not contain the gate token.
MARK="$TMP/gate-mark"
G="$TMP/gate-repo"
mkdir -p "$G/foam/plans" "$G/foam/prd"
printf 'plan\n' >"$G/foam/plans/PLAN-77-test.md"
printf 'prd\n' >"$G/foam/prd/PRD-77-test.md"
cat >"$G/AGENTS.md" <<EOF
verify-slice: printf 'slice\\n'
verify-pr: printf 'pr\\n'
verify-gate: sz=\$(wc -c < .orch/verify.log | tr -d '[:space:]'); printf 'gate-marker\\n'; sz2=\$(wc -c < .orch/verify.log | tr -d '[:space:]'); if grep -q gate-marker .orch/verify.log; then printf 'in-worker-log\\n' >> '$MARK'; fi; printf '%s %s\\n' "\$sz" "\$sz2" >> '$MARK'
EOF
git -C "$G" init -q
git -C "$G" config user.email t@t
git -C "$G" config user.name t
git -C "$G" add -A
git -C "$G" commit -qm init
STUB="$TMP/gate-stub"
mkdir -p "$STUB"
cat >"$STUB/stub-agent" <<'EOF'
#!/usr/bin/env bash
prompt="$(cat)"
case "$prompt" in
  *"Reviewer prompt"*)
    printf '%s\n' approved >"$(printf '%s\n' "$prompt" | sed -n 's/^Verdict file: //p' | head -n 1)"
    ;;
esac
exit 0
EOF
chmod +x "$STUB/stub-agent"
cat >"$STUB/gh" <<'EOF'
#!/usr/bin/env bash
case "$*" in
  *"issue view"*"--json body"*) printf '%s\n' "Goal" ;;
  *"api repos/"*"/issues/"*) echo OWNER ;;
  *"issue view"*) echo "Test Issue" ;;
  *"pr list"*) echo '[{"number":55,"state":"OPEN"}]' ;;
  *"pr checks"*) echo '[{"name":"ci","state":"SUCCESS","bucket":"pass"}]' ;;
  *"pr view"*) echo '{"mergeable":"MERGEABLE","state":"OPEN","headRefName":"feat/77-issue-77"}' ;;
  *) exit 0 ;;
esac
EOF
chmod +x "$STUB/gh"
set +e
gate_out="$(PATH="$STUB:$PATH" ORCH_AGENT="$STUB/stub-agent" ORCH_PROGRESS=0 ORCH_FRONTIER=0 \
  ORCH_GRAPH=0 ORCH_GRAPH_VERIFY=0 \
  bash "$SCRIPTS/orch.sh" --repo "$G" --mode ready-pickup --issue 77 --max-parallel 1 \
  --agent "$STUB/stub-agent" 2>&1)"
gate_rc=$?
set -e
assert_eq "$gate_rc" "0" "up-to-date product issue still finishes"
assert_contains "$gate_out" "done: issue 77 (PR 55 checks green, mergeable=MERGEABLE)" "meta-merge skipped, PR left open"
assert_eq "$(cat "$MARK")" "3 3" "verify-gate ran once and did not write the worker log"
if grep -q in-worker-log "$MARK"; then
  FAILS=$((FAILS + 1))
  printf 'FAIL gate token must not be in the worker log\n' >&2
else
  PASSES=$((PASSES + 1))
fi

echo "# 9. merge path passes the gate role; docs and template name the lines"
assert_contains "$(grep -F 'orch_run_verify' "$SCRIPTS/lib/meta.sh")" 'orch_run_verify "$wt" gate' "merge re-verify is gate"
tpl="$TROOT/../../../cda-agents/templates/AGENTS.base.md"
assert_contains "$(cat "$tpl")" "verify-slice:" "template has verify-slice"
assert_contains "$(cat "$tpl")" "verify-pr:" "template has verify-pr"
assert_contains "$(cat "$tpl")" "verify-gate:" "template has verify-gate"
doc="$TROOT/../../../../../doc/orchestration.md"
assert_contains "$(cat "$doc")" "verify[worker]:" "orchestration.md documents the dry-run line"
assert_contains "$(cat "$doc")" "verify[gate]:" "orchestration.md documents verify[gate]"

summary
