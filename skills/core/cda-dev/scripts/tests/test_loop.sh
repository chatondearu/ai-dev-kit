#!/usr/bin/env bash
set -euo pipefail
# Under orch.sh the env carries exported orch_* functions (BASH_FUNC_*). An
# inherited orch_progress_set changes what the loop logs, so drop them all before
# sourcing the libs this test needs.
while read -r _ _ _fn; do
  case "$_fn" in orch_*|_orch_*) unset -f "$_fn" ;; esac
done < <(declare -F)
unset _fn
TROOT="$(cd "$(dirname "$0")" && pwd)"
source "$TROOT/helpers.sh"
source "$TROOT/../lib/agents.sh"
source "$TROOT/../lib/verify.sh"
source "$TROOT/../lib/loop.sh"
source "$TROOT/../lib/graph.sh"
# --no-graph path: the same loop must still run verify and the grounding verifier.
export ORCH_GRAPH=0
# Tests 1-6 exercise verify/retry only; the verifier (default on, ADR-006) has its own tests below.
export ORCH_GRAPH_VERIFY=0

TMP="$(mktemp -d)"
FAKE="$(mktemp -d)"
PROMPT="$(mktemp)"
echo "fix" >"$PROMPT"
# Claude agents need a repo for their rendered permission settings (ADR-019).
export ORCH_REPO="$TMP/repo"
_ORIG_PATH="$PATH"
STUB_BASH="$(command -v bash)"

cleanup() {
  PATH="$_ORIG_PATH"
  rm -rf "$TMP" "$FAKE" "$PROMPT"
}
trap cleanup EXIT

# Test 1: Agent fails verify once then succeeds on iter 2
cat >"$FAKE/claude" <<EOF
#!$STUB_BASH
if [ -f step1 ]; then
  touch ok
else
  touch step1
fi
exit 0
EOF
chmod +x "$FAKE/claude"

cat >"$FAKE/npm" <<EOF
#!$STUB_BASH
test -f ok
EOF
chmod +x "$FAKE/npm"

printf '{"scripts":{"test":"npm test"}}\n' >"$TMP/package.json"

export PATH="$FAKE:$_ORIG_PATH" ORCH_AGENT=claude ORCH_MAX_ITER=3

set +e
out="$(orch_loop_worker "$TMP" "$PROMPT" 2>&1)"
rc=$?
set -e

assert_eq "$rc" "0" "loop succeeds when verify eventually passes"
assert_file "$TMP/ok" "verify passing artifact created"
assert_contains "$out" "orch loop iter 1" "logs iter 1"
assert_contains "$out" "orch loop iter 2" "logs iter 2"
assert_contains "$out" "verify ok" "logs verify ok"

# Test 2: Verify never succeeds -> exhausts ORCH_MAX_ITER and returns 1 with 'blocked'
TMP2="$(mktemp -d)"
printf '{"scripts":{"test":"npm test"}}\n' >"$TMP2/package.json"

cat >"$FAKE/npm" <<EOF
#!$STUB_BASH
exit 1
EOF

set +e
out2="$(ORCH_MAX_ITER=2 orch_loop_worker "$TMP2" "$PROMPT" 2>&1)"
rc2=$?
set -e
rm -rf "$TMP2"

assert_eq "$rc2" "4" "second quality failure blocks for the parent"
assert_contains "$out2" "quality: verify failed" "quality block names the failure"
assert_contains "$out2" "parent decides the next tier" "quality block asks the parent"
assert_contains "$out2" "orch loop iter 2/2" "one same-tier retry"

# Test 2b: retry prompt carries the failed verify output (ADR-006)
TMP2B="$(mktemp -d)"
printf '{"scripts":{"test":"npm test"}}\n' >"$TMP2B/package.json"
cat >"$FAKE/npm" <<EOF
#!$STUB_BASH
echo "assertion failed: expected 1 got 2"
exit 1
EOF
cat >"$FAKE/claude-record" <<EOF
#!$STUB_BASH
cat >>.orch/seen-prompts.txt
exit 0
EOF
chmod +x "$FAKE/claude-record"
mkdir -p "$TMP2B/.orch"
set +e
ORCH_AGENT="$FAKE/claude-record" ORCH_MAX_ITER=2 orch_loop_worker "$TMP2B" "$PROMPT" >/dev/null 2>&1
set -e
retry="$TMP2B/.orch/worker-prompt-retry.md"
assert_file "$retry" "retry prompt written after failed verify"
assert_contains "$(cat "$retry")" "## Previous verify output (failed)" "retry prompt has verify section"
assert_contains "$(cat "$retry")" "assertion failed: expected 1 got 2" "retry prompt carries verify output"
assert_contains "$(head -n 1 "$retry")" "fix" "retry prompt keeps the original prompt"
assert_contains "$(cat "$TMP2B/.orch/seen-prompts.txt")" "assertion failed" "iteration 2 agent received the verify output"
rm -rf "$TMP2B"

# Test 2c: no verify command and no allow-no-verify -> rc 3, blocked (fail closed)
TMP2C="$(mktemp -d)"
set +e
out_nov="$(ORCH_AGENT="$FAKE/claude" ORCH_MAX_ITER=2 orch_loop_worker "$TMP2C" "$PROMPT" 2>&1)"
rc_nov=$?
set -e
rm -rf "$TMP2C"
assert_eq "$rc_nov" "3" "loop returns 3 when no verify command"
assert_contains "$out_nov" "verify: no command (add 'orch: allow-no-verify'" "logs no-verify reason"

# Test 2d: stale verifier-ok from a previous pass must not pass a failing verifier (ADR-006)
TMP2D="$(mktemp -d)"
printf '{"scripts":{"test":"npm test"}}\n' >"$TMP2D/package.json"
mkdir -p "$TMP2D/.orch" "$TMP2D/prompts"
touch "$TMP2D/.orch/verifier-ok"
printf '# Verifier (grounding node)\n' >"$TMP2D/prompts/verifier.md"
cat >"$FAKE/npm" <<EOF
#!$STUB_BASH
exit 0
EOF
cat >"$FAKE/claude-verifier-fail" <<EOF
#!$STUB_BASH
case "\$(cat)" in *"Verifier (grounding node)"*) echo "- not grounded" >.orch/verifier-fail ;; esac
exit 0
EOF
chmod +x "$FAKE/claude-verifier-fail"
set +e
out_stale="$(ORCH_GRAPH_VERIFY=1 ORCH_PROMPTS_DIR="$TMP2D/prompts" ORCH_REPO="$TMP2D" ORCH_AGENT="$FAKE/claude-verifier-fail" \
  ORCH_MAX_ITER=1 orch_loop_worker "$TMP2D" "$PROMPT" 2>&1)"
rc_stale=$?
set -e
assert_eq "$rc_stale" "1" "stale verifier-ok + verifier-fail -> loop fails (also with ORCH_GRAPH=0)"
assert_contains "$out_stale" "grounding verifier failed" "logs grounding verifier failure"
rm -rf "$TMP2D"

# Test 2e: verifier failure -> next iteration's prompt carries .orch/verifier-fail
TMP2E="$(mktemp -d)"
printf '{"scripts":{"test":"npm test"}}\n' >"$TMP2E/package.json"
mkdir -p "$TMP2E/.orch" "$TMP2E/prompts"
printf '# Verifier (grounding node)\n' >"$TMP2E/prompts/verifier.md"
cat >"$FAKE/claude-verifier-reason" <<EOF
#!$STUB_BASH
p="\$(cat)"
echo "\$p" >>.orch/seen-prompts.txt
case "\$p" in *"Verifier (grounding node)"*) echo "- plan item 3 not implemented" >.orch/verifier-fail ;; esac
exit 0
EOF
chmod +x "$FAKE/claude-verifier-reason"
set +e
ORCH_GRAPH_VERIFY=1 ORCH_PROMPTS_DIR="$TMP2E/prompts" ORCH_REPO="$TMP2E" ORCH_AGENT="$FAKE/claude-verifier-reason" \
  ORCH_MAX_ITER=2 orch_loop_worker "$TMP2E" "$PROMPT" >/dev/null 2>&1
set -e
retry="$TMP2E/.orch/worker-prompt-retry.md"
assert_file "$retry" "retry prompt written after failed verifier"
assert_contains "$(cat "$retry")" "plan item 3 not implemented" "retry prompt carries verifier reasons"
assert_contains "$(head -n 1 "$retry")" "fix" "verifier retry keeps the original prompt"
assert_contains "$(cat "$TMP2E/.orch/seen-prompts.txt")" "## Previous verifier findings" "iteration 2 agent received the verifier reasons"
rm -rf "$TMP2E"

# Test 2f: missing prompts/verifier.md fails closed (never a silent pass)
TMP2F="$(mktemp -d)"
printf '{"scripts":{"test":"npm test"}}\n' >"$TMP2F/package.json"
set +e
out_nov="$(ORCH_GRAPH_VERIFY=1 ORCH_PROMPTS_DIR="$TMP2F/nope" ORCH_REPO="$TMP2F" ORCH_AGENT="$FAKE/claude" \
  ORCH_MAX_ITER=1 orch_loop_worker "$TMP2F" "$PROMPT" 2>&1)"
rc_nov=$?
set -e
rm -rf "$TMP2F"
assert_eq "$rc_nov" "1" "missing verifier prompt -> loop fails"
assert_contains "$out_nov" "verifier prompt missing" "logs the missing verifier prompt"

# Test 2g: a quality failure retries once at the same tier, then blocks (ADR-024).
# The loop never climbs to a stronger model.
assert_eq "$(orch_loop_failure_kind "agent exited 1")" "infra" "agent crash is infra"
assert_eq "$(orch_loop_failure_kind "verify failed")" "quality" "red verify is quality"
assert_eq "$(orch_loop_failure_kind "grounding verifier failed")" "quality" "grounding miss is quality"
TMP2G="$(mktemp -d)"
printf '{"scripts":{"test":"npm test"}}\n' >"$TMP2G/package.json"
cat >"$FAKE/npm" <<EOF
#!$STUB_BASH
exit 1
EOF
cat >"$FAKE/claude" <<EOF
#!$STUB_BASH
echo "\$*" >>"$TMP2G/calls.txt"
exit 0
EOF
set +e
out_esc="$(ORCH_AGENT=claude ORCH_MAX_ITER=5 orch_loop_worker "$TMP2G" "$PROMPT" 2>&1)"
rc_esc=$?
set -e
assert_eq "$rc_esc" "4" "second quality failure -> rc 4"
assert_eq "$(wc -l <"$TMP2G/calls.txt" | tr -d ' ')" "2" "two iterations, then blocked (not 5)"
assert_contains "$(sed -n 1p "$TMP2G/calls.txt")" "--model sonnet --effort medium" "iteration 1 runs at medium"
assert_contains "$(sed -n 2p "$TMP2G/calls.txt")" "--model sonnet --effort medium" "iteration 2 stays at medium"
assert_eq "$(grep -c -- '--model opus' "$TMP2G/calls.txt" || true)" "0" "a red verify does not climb to opus"
assert_contains "$out_esc" "quality: verify failed; parent decides the next tier" "block names quality and the parent"

# A start tier (graph-plan task) is kept for the retry. It does not climb.
rm -f "$TMP2G/calls.txt"
out_esc="$(ORCH_AGENT=claude ORCH_MAX_ITER=5 ORCH_TIER=small orch_loop_worker "$TMP2G" "$PROMPT" 2>&1 || true)"
assert_eq "$(wc -l <"$TMP2G/calls.txt" | tr -d ' ')" "2" "start tier, one retry, stop"
assert_contains "$(sed -n 1p "$TMP2G/calls.txt")" "--effort low" "start tier small"
assert_contains "$(sed -n 2p "$TMP2G/calls.txt")" "--effort low" "retry stays small"

# Pinned command: same rule, one quality retry, no model climb.
rm -f "$TMP2G/calls.txt"
set +e
out_esc="$(ORCH_AGENT="claude --model haiku" ORCH_MAX_ITER=3 orch_loop_worker "$TMP2G" "$PROMPT" 2>&1)"
rc_esc=$?
set -e
assert_eq "$rc_esc" "4" "pinned role blocks on the second quality failure"
assert_eq "$(wc -l <"$TMP2G/calls.txt" | tr -d ' ')" "2" "pinned role retries once"
assert_eq "$(grep -c -- '--model opus' "$TMP2G/calls.txt" || true)" "0" "pinned role never climbs"
rm -rf "$TMP2G"

# Test 2h: a red verify retries the worker at the same tier; the verifier keeps its own (ADR-024).
TMP2H="$(mktemp -d)"
printf '{"scripts":{"test":"npm test"}}\n' >"$TMP2H/package.json"
mkdir -p "$TMP2H/prompts"
printf '# Verifier (grounding node)\n' >"$TMP2H/prompts/verifier.md"
cat >"$FAKE/npm" <<EOF
#!$STUB_BASH
# Red on the first run only.
[ -f "$TMP2H/verified-once" ] && exit 0
touch "$TMP2H/verified-once"
exit 1
EOF
cat >"$FAKE/claude" <<EOF
#!$STUB_BASH
case "\$(cat)" in
  *"Verifier (grounding node)"*) echo "verifier \$*" >>"$TMP2H/calls.txt"; touch .orch/verifier-ok ;;
  *) echo "worker \$*" >>"$TMP2H/calls.txt" ;;
esac
exit 0
EOF
set +e
ORCH_GRAPH_VERIFY=1 ORCH_PROMPTS_DIR="$TMP2H/prompts" ORCH_REPO="$TMP2H" ORCH_AGENT=claude \
  ORCH_MAX_ITER=3 orch_loop_worker "$TMP2H" "$PROMPT" >/dev/null 2>&1
rc_ver=$?
set -e
assert_eq "$rc_ver" "0" "loop passes once verify turns green"
assert_contains "$(sed -n 2p "$TMP2H/calls.txt")" "--model sonnet --effort medium" "worker retry stays at medium"
assert_eq "$(grep -c -- '--model opus' "$TMP2H/calls.txt" || true)" "0" "retry does not climb to opus"
assert_eq "$(sed -n 3p "$TMP2H/calls.txt" | cut -d" " -f1)" "verifier" "third call is the verifier"
assert_contains "$(sed -n 3p "$TMP2H/calls.txt")" "--model sonnet --effort medium" "verifier stays at medium"
rm -rf "$TMP2H"

# Test 3: Prompt substitution helper
TMP_TPL="$(mktemp)"
TMP_DEST="$(mktemp -u)"
printf 'Issue: {{ISSUE}}, WT: {{WORKTREE}}, Unknown: {{UNKNOWN_KEY}}\n' >"$TMP_TPL"
orch_render_prompt "$TMP_TPL" "$TMP_DEST" "ISSUE=99" "WORKTREE=/tmp/wt-99"
dest_content="$(cat "$TMP_DEST")"
rm -f "$TMP_TPL" "$TMP_DEST"
assert_contains "$dest_content" "Issue: 99" "prompt helper substitutes known key"
assert_contains "$dest_content" "WT: /tmp/wt-99" "prompt helper substitutes second key"
assert_contains "$dest_content" "Unknown: N/A" "prompt helper converts unknown key to N/A"

# Tests 4-6 opt into verify 'true' via ORCH_ALLOW_NO_VERIFY=1 (issue body `orch: allow-no-verify`).
export ORCH_ALLOW_NO_VERIFY=1

# Test 4: When verify is fallback 'true' and agent fails -> blocked (not silently passed)
TMP_EMPTY="$(mktemp -d)"
cat >"$FAKE/claude-fail" <<EOF
#!$STUB_BASH
exit 1
EOF
chmod +x "$FAKE/claude-fail"

set +e
out_fail="$(ORCH_AGENT="$FAKE/claude-fail" ORCH_MAX_ITER=2 orch_loop_worker "$TMP_EMPTY" "$PROMPT" 2>&1)"
rc_fail=$?
set -e
rm -rf "$TMP_EMPTY"

assert_eq "$rc_fail" "4" "agent crash is an infra block"
assert_contains "$out_fail" "infra: agent exited 1" "infra block names the crash"

# Test 5: When verify is fallback 'true' and agent succeeds (exit 0) -> loop succeeds
TMP_EMPTY2="$(mktemp -d)"
cat >"$FAKE/claude-pass" <<EOF
#!$STUB_BASH
exit 0
EOF
chmod +x "$FAKE/claude-pass"

set +e
out_pass="$(ORCH_AGENT="$FAKE/claude-pass" ORCH_MAX_ITER=2 orch_loop_worker "$TMP_EMPTY2" "$PROMPT" 2>&1)"
rc_pass=$?
set -e
rm -rf "$TMP_EMPTY2"

assert_eq "$rc_pass" "0" "loop succeeds when verify is true and agent exits 0"
assert_contains "$out_pass" "verify ok" "logs verify ok on agent exit 0"

# Test 6: When verify is fallback 'true', agent exits 1, but sentinel .orch/agent-ok exists -> succeeds
TMP_EMPTY3="$(mktemp -d)"
cat >"$FAKE/claude-sentinel" <<EOF
#!$STUB_BASH
mkdir -p .orch
touch .orch/agent-ok
exit 1
EOF
chmod +x "$FAKE/claude-sentinel"

set +e
out_sentinel="$(ORCH_AGENT="$FAKE/claude-sentinel" ORCH_MAX_ITER=2 orch_loop_worker "$TMP_EMPTY3" "$PROMPT" 2>&1)"
rc_sentinel=$?
set -e
rm -rf "$TMP_EMPTY3"

assert_eq "$rc_sentinel" "0" "loop succeeds when agent exits 1 but .orch/agent-ok sentinel exists"
assert_contains "$out_sentinel" "verify ok" "logs verify ok when sentinel present"
unset ORCH_ALLOW_NO_VERIFY

# Test 7 (M11): an agent crash fails the iteration even when a real verify would pass
# on the untouched tree; verify never runs for that iteration.
TMP_CRASH="$(mktemp -d)"
set +e
out_crash="$(ORCH_VERIFY='touch verify-ran' ORCH_AGENT="$FAKE/claude-fail" ORCH_MAX_ITER=2 \
  orch_loop_worker "$TMP_CRASH" "$PROMPT" 2>&1)"
rc_crash=$?
set -e
assert_eq "$rc_crash" "4" "agent exit != 0 is an infra block, not a pass (M11)"
assert_contains "$out_crash" "infra: agent exited 1" "crash reason logged"
if [ -e "$TMP_CRASH/verify-ran" ]; then
  FAILS=$((FAILS + 1)); echo "FAIL verify must not run after an agent crash" >&2
else
  PASSES=$((PASSES + 1))
fi
rm -rf "$TMP_CRASH"

# Test 7b: a steer file stops the print-mode attempt, continues once at the
# same tier, and a second steer blocks. The kill must not look like infra.
TMP_STEER="$(mktemp -d)"
STEER_PROMPT="$(mktemp)"
printf 'fix\n' >"$STEER_PROMPT"
cat >"$FAKE/claude" <<EOF
#!$STUB_BASH
p="\$(cat)"
printf '%s\n' "\$*" >>"$TMP_STEER/calls.txt"
printf '%s\n' "\$p" >>"$TMP_STEER/prompts.txt"
case "\$p" in
  *"## Correction"*) exit 0 ;;
esac
mkdir -p "$TMP_STEER/.orch/run"
printf 'rename the helper\n' >"$TMP_STEER/.orch/run/77.steer"
sleep 5
exit 0
EOF
chmod +x "$FAKE/claude"
set +e
out_steer="$(ORCH_WORKER_ID=77 ORCH_REPO="$TMP_STEER" ORCH_VERIFY='exit 0' ORCH_AGENT=claude \
  ORCH_MAX_ITER=3 orch_loop_worker "$TMP_STEER" "$STEER_PROMPT" 2>&1)"
rc_steer=$?
set -e
assert_eq "$rc_steer" "0" "one steer then verify passes"
assert_contains "$out_steer" "orch loop: steered" "steer is logged"
assert_contains "$(cat "$STEER_PROMPT")" "## Correction" "prompt file gains the correction"
assert_contains "$(cat "$STEER_PROMPT")" "rename the helper" "prompt file gains the steer text"
assert_contains "$(cat "$TMP_STEER/prompts.txt")" "## Correction" "second attempt reads the correction"
assert_contains "$(sed -n 1p "$TMP_STEER/calls.txt")" "--model sonnet --effort medium" "steer attempt stays medium"
assert_contains "$(sed -n 2p "$TMP_STEER/calls.txt")" "--model sonnet --effort medium" "continuation stays medium"
assert_eq "$(grep -c -- '--model opus' "$TMP_STEER/calls.txt" || true)" "0" "a steer does not climb"
if [ -e "$TMP_STEER/.orch/run/77.steer" ]; then
  FAILS=$((FAILS + 1)); echo "FAIL steer file must be consumed" >&2
else
  PASSES=$((PASSES + 1))
fi
if [[ "$out_steer" == *"infra:"* ]]; then
  FAILS=$((FAILS + 1)); echo "FAIL a steer must not be classified as infra" >&2
else
  PASSES=$((PASSES + 1))
fi

# Second steer in the same run blocks. Tier stays.
cat >"$FAKE/claude" <<EOF
#!$STUB_BASH
printf '%s\n' "\$*" >>"$TMP_STEER/calls2.txt"
mkdir -p "$TMP_STEER/.orch/run"
printf 'stop\n' >"$TMP_STEER/.orch/run/78.steer"
sleep 5
exit 0
EOF
STEER_PROMPT2="$(mktemp)"
printf 'fix\n' >"$STEER_PROMPT2"
set +e
out_steer2="$(ORCH_WORKER_ID=78 ORCH_REPO="$TMP_STEER" ORCH_VERIFY='exit 0' ORCH_AGENT=claude \
  ORCH_MAX_ITER=3 orch_loop_worker "$TMP_STEER" "$STEER_PROMPT2" 2>&1)"
rc_steer2=$?
set -e
assert_eq "$rc_steer2" "4" "second steer blocks for the parent"
assert_contains "$out_steer2" "steered twice; parent decides" "second steer names the parent"
assert_contains "$(sed -n 1p "$TMP_STEER/calls2.txt")" "--model sonnet --effort medium" "first steer stays medium"
assert_contains "$(sed -n 2p "$TMP_STEER/calls2.txt")" "--model sonnet --effort medium" "second steer stays medium"
assert_eq "$(grep -c -- '--model opus' "$TMP_STEER/calls2.txt" || true)" "0" "two steers do not climb"
assert_eq "$(wc -l <"$TMP_STEER/calls2.txt" | tr -d ' ')" "2" "no third attempt after the second steer"

# An agent that exits 7 by itself, with no steer file, is a crash (infra), not a steer.
cat >"$FAKE/claude" <<EOF
#!$STUB_BASH
printf '%s\n' "\$*" >>"$TMP_STEER/calls3.txt"
exit 7
EOF
STEER_PROMPT3="$(mktemp)"
printf 'fix\n' >"$STEER_PROMPT3"
set +e
out_steer3="$(ORCH_WORKER_ID=79 ORCH_REPO="$TMP_STEER" ORCH_VERIFY='exit 0' ORCH_AGENT=claude \
  ORCH_MAX_ITER=3 orch_loop_worker "$TMP_STEER" "$STEER_PROMPT3" 2>&1)"
rc_steer3=$?
set -e
assert_eq "$rc_steer3" "4" "an agent exit 7 without a steer blocks"
assert_contains "$out_steer3" "infra: agent exited 7" "an agent exit 7 is infra"
if grep -q "## Correction" "$STEER_PROMPT3"; then
  FAILS=$((FAILS + 1)); echo "FAIL exit 7 without a steer must not add a correction" >&2
else
  PASSES=$((PASSES + 1))
fi

# A steer left from an earlier run (written outside implement/fix) is dropped at start.
cat >"$FAKE/claude" <<EOF
#!$STUB_BASH
printf '%s\n' "\$*" >>"$TMP_STEER/calls4.txt"
exit 0
EOF
STEER_PROMPT4="$(mktemp)"
printf 'fix\n' >"$STEER_PROMPT4"
printf 'stale\n' >"$TMP_STEER/.orch/run/80.steer"
set +e
out_steer4="$(ORCH_WORKER_ID=80 ORCH_REPO="$TMP_STEER" ORCH_VERIFY='exit 0' ORCH_AGENT=claude \
  ORCH_MAX_ITER=3 orch_loop_worker "$TMP_STEER" "$STEER_PROMPT4" 2>&1)"
rc_steer4=$?
set -e
assert_eq "$rc_steer4" "0" "a stale steer does not disturb a new run"
assert_eq "$(wc -l <"$TMP_STEER/calls4.txt" | tr -d ' ')" "1" "a stale steer does not kill the new agent"
if [ -e "$TMP_STEER/.orch/run/80.steer" ] || grep -q "stale" "$STEER_PROMPT4"; then
  FAILS=$((FAILS + 1)); echo "FAIL a stale steer must be dropped, not applied" >&2
else
  PASSES=$((PASSES + 1))
fi

# A steer with ORCH_MAX_ITER=1 (review-fix run) still continues once.
cat >"$FAKE/claude" <<EOF
#!$STUB_BASH
p="\$(cat)"
printf '%s\n' "\$*" >>"$TMP_STEER/calls5.txt"
case "\$p" in
  *"## Correction"*) exit 0 ;;
esac
printf 'again\n' >"$TMP_STEER/.orch/run/81.steer"
sleep 5
exit 0
EOF
STEER_PROMPT5="$(mktemp)"
printf 'fix\n' >"$STEER_PROMPT5"
set +e
ORCH_WORKER_ID=81 ORCH_REPO="$TMP_STEER" ORCH_VERIFY='exit 0' ORCH_AGENT=claude \
  ORCH_MAX_ITER=1 orch_loop_worker "$TMP_STEER" "$STEER_PROMPT5" >/dev/null 2>&1
rc_steer5=$?
set -e
assert_eq "$rc_steer5" "0" "a steer does not use the last iteration"
rm -rf "$TMP_STEER"
rm -f "$STEER_PROMPT" "$STEER_PROMPT2" "$STEER_PROMPT3" "$STEER_PROMPT4" "$STEER_PROMPT5"

# Test 8 (M14): the review verdict comes only from .orch/review-verdict, never stdout,
# and the reviewer keeps the parent-set tier (ADR-024).
TMP_REV="$(mktemp -d)"
cat >"$FAKE/reviewer" <<EOF
#!$STUB_BASH
echo "tier=\${ORCH_TIER:-} dir=\${ORCH_REVIEW_DIR:-} REVIEW: approved"
[ -z "\${STUB_VERDICT:-}" ] || echo "\$STUB_VERDICT" >"$TMP_REV/rd/verdict"
[ -z "\${STUB_PLANT:-}" ] || { mkdir -p .orch; echo approved >.orch/review-verdict; }
exit "\${STUB_RC:-0}"
EOF
chmod +x "$FAKE/reviewer"
mkdir -p "$TMP_REV/rd"
echo "Reviewer prompt" >"$TMP_REV/rd/prompt.md"
rv() {
  set +e
  ORCH_REVIEW_DIR="$TMP_REV/rd" ORCH_TIER=large ORCH_AGENT="$FAKE/reviewer" \
    orch_review_run "$TMP_REV" "$TMP_REV/r.log" 2>/dev/null
  echo $?
  set -e
}
assert_eq "$(rv)" "3" "stdout 'REVIEW: approved' without verdict file is a review error"
assert_eq "$(STUB_VERDICT=approved rv)" "0" "verdict file approved passes"
assert_eq "$(STUB_VERDICT=changes_requested rv)" "1" "verdict file changes_requested fails"
assert_eq "$(STUB_VERDICT=error rv)" "3" "verdict file error is a review error"
assert_eq "$(STUB_VERDICT=approved STUB_RC=1 rv)" "3" "a crashed reviewer is a review error even with an approved file"
echo approved >"$TMP_REV/rd/verdict"
assert_eq "$(rv)" "3" "a stale verdict file is cleared before the review"
assert_eq "$(STUB_PLANT=1 rv)" "3" "code under review writing the old fixed path cannot approve"
set +e
ORCH_REVIEW_DIR= ORCH_AGENT="$FAKE/reviewer" STUB_VERDICT=approved orch_review_run "$TMP_REV" "$TMP_REV/r.log" 2>/dev/null
rc_novf=$?
set -e
assert_eq "$rc_novf" "3" "no review dir is a review error"
assert_contains "$(cat "$TMP_REV/r.log")" "tier=large dir= REVIEW" "reviewer keeps the parent tier and hides the review dir"
rm -rf "$TMP_REV"

summary
