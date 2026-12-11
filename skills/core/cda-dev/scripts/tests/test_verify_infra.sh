#!/usr/bin/env bash
# ADR-020: a lab/compose/daemon verify failure is blocked, not a graph-fix hop.
set -euo pipefail
TROOT="$(cd "$(dirname "$0")" && pwd)"
source "$TROOT/helpers.sh"
source "$TROOT/../lib/agents.sh"
source "$TROOT/../lib/verify.sh"
source "$TROOT/../lib/loop.sh"
source "$TROOT/../lib/graph.sh"
source "$TROOT/../lib/progress.sh"
export ORCH_GRAPH=0 ORCH_GRAPH_VERIFY=0 ORCH_PROGRESS=0 ORCH_TMUX=0

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

write_log() {
  printf '%s\n' "$2" >"$1"
}

# --- classifier ---
lab_log="$TMP/lab.log"
write_log "$lab_log" "$(cat <<'EOF'
check: ok

==> lab up: lab_up
Error: cannot connect to Podman socket
ci-local: step "lab up" failed

== ci-local summary (abc, 4s) ==
pass  fmt (1s)
FAIL  lab up (2s)
result: FAIL
EOF
)"
assert_eq "$(orch_verify_failure_class 'bash scripts/ci-local.sh --e2e' "$lab_log")" "lab-up" \
  "lab-up step wins over a podman line in the same log"

down_log="$TMP/down.log"
write_log "$down_log" "$(cat <<'EOF'
== ci-local summary (abc, 4s) ==
pass  lab e2e (3s)
FAIL  lab down (1s)
result: FAIL
EOF
)"
assert_eq "$(orch_verify_failure_class 'bash scripts/ci-local.sh --e2e' "$down_log")" "lab-down" \
  "lab down summary is infra"

compose_step="$TMP/compose-step.log"
write_log "$compose_step" 'ci-local: step "compose" failed'
assert_eq "$(orch_verify_failure_class 'bash scripts/ci-local.sh' "$compose_step")" "compose" \
  "compose step is infra"

daemon_log="$TMP/daemon.log"
write_log "$daemon_log" 'Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?'
assert_eq "$(orch_verify_failure_class 'docker info' "$daemon_log")" "daemon" "docker daemon is infra"

podman_log="$TMP/podman.log"
write_log "$podman_log" 'Error: cannot connect to Podman socket at unix:///run/podman/podman.sock'
assert_eq "$(orch_verify_failure_class 'podman info' "$podman_log")" "daemon" "podman daemon is infra"

missing_log="$TMP/missing.log"
write_log "$missing_log" 'Error: No such container: neomind-lab-vps'
assert_eq "$(orch_verify_failure_class 'docker start neomind-lab-vps' "$missing_log")" "containers" \
  "missing container is infra"

compose_log="$TMP/compose.log"
write_log "$compose_log" 'Error: executing /usr/bin/podman-compose up: exit status 125'
assert_eq "$(orch_verify_failure_class 'bash scripts/ci-local.sh' "$compose_log")" "compose" \
  "compose exit status is infra"

product_log="$TMP/product.log"
write_log "$product_log" "$(cat <<'EOF'
check: ok
test result: FAILED
assertion failed: container web was mentioned in passing
docker socket path looked wrong
No such container showed up in the fixture text
EOF
)"
assert_eq "$(orch_verify_failure_class 'bash scripts/ci-local.sh --e2e' "$product_log")" "product" \
  "a test that mentions a container stays product"

nextest_log="$TMP/nextest.log"
write_log "$nextest_log" "$(cat <<'EOF'
Cannot connect to the Docker daemon at unix:///var/run/docker.sock
ci-local: step "nextest" failed
FAIL  nextest (8s)
EOF
)"
assert_eq "$(orch_verify_failure_class 'bash scripts/ci-local.sh' "$nextest_log")" "product" \
  "a product step stays product when the body names docker"

empty_log="$TMP/empty.log"
: >"$empty_log"
assert_eq "$(orch_verify_failure_class 'docker compose up -d' "$empty_log")" "product" \
  "empty log is product"
assert_eq "$(orch_verify_failure_class 'npm test' "$TMP/no-such.log")" "product" \
  "unreadable log is product"

cmd_log="$TMP/cmd.log"
write_log "$cmd_log" 'network failed'
assert_eq "$(orch_verify_failure_class 'docker compose up -d' "$cmd_log")" "compose" \
  "a compose command is the failing step"
assert_eq "$(orch_verify_failure_class 'bash scripts/ci-local.sh --e2e' "$cmd_log")" "product" \
  "unknown ci-local text stays product"

if [ "$(id -u)" -ne 0 ]; then
  chmod 000 "$cmd_log"
  assert_eq "$(orch_verify_failure_class 'docker compose up -d' "$cmd_log")" "product" \
    "unreadable log is product"
  chmod 644 "$cmd_log"
fi

# --- worker loop: next hop ---
FAKE="$TMP/fake"
mkdir -p "$FAKE"
cat >"$FAKE/ok-agent" <<'EOF'
#!/usr/bin/env bash
exit 0
EOF
chmod +x "$FAKE/ok-agent"
PROMPT="$TMP/prompt.md"
printf 'fix\n' >"$PROMPT"
orch_test_stub_cdamux "$TMP"
export CDAMUX_AGENT_ID="a-parent461" ORCH_RUN_ID="run-461" ORCH_REPO="$TMP" \
  ORCH_AGENT="$FAKE/ok-agent" ORCH_MAX_ITER=3

lab_wt="$TMP/lab-wt"
mkdir -p "$lab_wt"
cat >"$lab_wt/lab-fail.sh" <<'EOF'
#!/usr/bin/env bash
cat <<'LOG'
check: ok

==> lab up: lab_up
ci-local: step "lab up" failed

== ci-local summary (abc, 4s) ==
FAIL  lab up (2s)
result: FAIL
LOG
exit 1
EOF
chmod +x "$lab_wt/lab-fail.sh"
export ORCH_WORKER_ID=461 ORCH_VERIFY='bash ./lab-fail.sh'
set +e
lab_out="$(orch_loop_worker "$lab_wt" "$PROMPT" 2>&1)"
lab_rc=$?
set -e
assert_eq "$lab_rc" "5" "lab-up verify returns blocked"
if [[ "$lab_out" == *"graph fix"* ]]; then saw_fix=yes; else saw_fix=no; fi
assert_eq "$saw_fix" "no" "lab-up does not schedule graph fix"
assert_contains "$lab_out" "verify blocked: lab-up" "lab-up reason names the class"
assert_eq "$(test -e "$lab_wt/.orch/worker-prompt-retry.md" && echo yes || echo no)" "no" \
  "lab-up does not write a fix prompt"
assert_eq "$(cat "$TMP/.orch/run/461.status")" "blocked|verify blocked: lab-up" "issue phase blocked"
inbox="$CDAMUX_HOME/inbox/a-parent461.jsonl"
assert_file "$inbox" "parent report recorded"
assert_eq "$(wc -l <"$inbox" | tr -d ' ')" "1" "one parent message"
assert_eq "$(jq -r .kind "$inbox")" "error" "parent kind is error (wakes now)"
assert_contains "$(jq -r .text "$inbox")" "461" "report names the issue"
assert_contains "$(jq -r .text "$inbox")" "lab-up" "report names the class"
assert_eq "$(cat "$TMP/.orch/run/run-461.461.parent_msg")" "error" "marker records error"

product_wt="$TMP/product-wt"
mkdir -p "$product_wt"
cat >"$product_wt/test-fail.sh" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' 'assertion failed: container web was mentioned in passing'
exit 1
EOF
chmod +x "$product_wt/test-fail.sh"
export ORCH_WORKER_ID=462 ORCH_VERIFY='bash ./test-fail.sh' ORCH_MAX_ITER=2
set +e
product_out="$(orch_loop_worker "$product_wt" "$PROMPT" 2>&1)"
product_rc=$?
set -e
assert_eq "$product_rc" "4" "product failure retries once at the same tier, then blocks (ADR-024)"
assert_contains "$product_out" "quality: verify failed" "product failure is classified quality"
assert_contains "$product_out" "graph fix" "product failure schedules a fix hop"
assert_file "$product_wt/.orch/worker-prompt-retry.md" "product failure writes a fix prompt"
assert_contains "$(cat "$product_wt/.orch/worker-prompt-retry.md")" "container web" \
  "fix prompt carries the test output"

empty_wt="$TMP/empty-wt"
mkdir -p "$empty_wt"
export ORCH_WORKER_ID=463 ORCH_VERIFY='exit 1' ORCH_MAX_ITER=2
set +e
empty_out="$(orch_loop_worker "$empty_wt" "$PROMPT" 2>&1)"
empty_rc=$?
set -e
assert_eq "$empty_rc" "4" "empty verify log stays on the product path"
assert_contains "$empty_out" "graph fix" "empty log schedules a fix hop"
# Quality blocks report to the parent (ADR-024), but only the host-lab failure is a lab-up report.
assert_eq "$(grep -c 'lab-up' "$CDAMUX_HOME/inbox/a-parent461.jsonl")" "1" \
  "empty and product failures add no second host-lab report"

summary
