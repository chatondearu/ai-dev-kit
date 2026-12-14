#!/usr/bin/env bash
# #550: the repo lock (.orch/orch.lock, flock on fd 8) is held only by the orch.sh
# run that took it. A detached child of `cdamux msg send` (the long-lived waker)
# must not keep it after the run exits, and a `lock held` line names the holder.
set -euo pipefail
TROOT="$(cd "$(dirname "$0")" && pwd)"
SCRIPTS="$(cd "$TROOT/.." && pwd)"
# shellcheck source=helpers.sh
source "$TROOT/helpers.sh"

if ! command -v flock >/dev/null 2>&1; then
  echo "skip: flock(1) not on PATH"
  exit 0
fi

TMP="$(mktemp -d)"
STUB="$(mktemp -d)"
SLEEPERS="$STUB/sleepers"
HOLDER=""
cleanup() {
  local p
  if [ -f "$SLEEPERS" ]; then
    while read -r p; do kill "$p" 2>/dev/null || true; done <"$SLEEPERS"
  fi
  [ -z "$HOLDER" ] || kill "$HOLDER" 2>/dev/null || true
  git -C "$TMP" worktree prune 2>/dev/null || true
  rm -rf "$TMP" "$STUB"
}
trap cleanup EXIT

git -C "$TMP" init -q
git -C "$TMP" config user.email t@t
git -C "$TMP" config user.name t
mkdir -p "$TMP/foam/plans"
echo x >"$TMP/foam/plans/PLAN-7-lock.md"
git -C "$TMP" add foam
git -C "$TMP" commit -qm init
LOCK="$TMP/.orch/orch.lock"

# `msg send` leaves a detached process behind, like the real `cdamux msg wake`:
# stdio redirected, every other inherited fd kept.
cat >"$STUB/cdamux" <<CDAMUX
#!/usr/bin/env bash
if [ "\${1:-}" = msg ] && [ "\${2:-}" = send ]; then
  sleep 60 </dev/null >/dev/null 2>&1 &
  echo "\$!" >>"$SLEEPERS"
fi
exit 0
CDAMUX
cat >"$STUB/gh" <<'GH'
#!/usr/bin/env bash
exit 0
GH
cat >"$STUB/stub-agent" <<'AG'
#!/usr/bin/env bash
cat >/dev/null
exit 0
AG
chmod +x "$STUB/cdamux" "$STUB/gh" "$STUB/stub-agent"
PATH="$STUB:$PATH"
export ORCH_VERIFY=true ORCH_PROGRESS=0 ORCH_FRONTIER=0 ORCH_ALLOW_NO_CHECKS=1
export CDAMUX_AGENT_ID=a-test1
ORCH_ARGS=(--repo "$TMP" --mode ready-pickup --issue 7 --agent "$STUB/stub-agent" --no-progress --max-iter 1)

echo "# a background child of msg send does not keep the lock after the run"
set -m # own process group: orch's `kill 0` must not reach this test
set +e
bash "$SCRIPTS/orch.sh" "${ORCH_ARGS[@]}" >"$TMP/run.log" 2>&1
set -e
set +m
assert_file "$SLEEPERS" "the run sent a parent message"
sleeper="$(head -n1 "$SLEEPERS" 2>/dev/null || true)"
if [ -n "$sleeper" ] && kill -0 "$sleeper" 2>/dev/null; then
  PASSES=$((PASSES + 1))
else
  FAILS=$((FAILS + 1))
  echo "FAIL the msg send child is still alive after the run" >&2
fi
if flock -n "$LOCK" -c true; then
  PASSES=$((PASSES + 1))
else
  FAILS=$((FAILS + 1))
  echo "FAIL .orch/orch.lock still held after the run exited" >&2
  cat "$TMP/run.log" >&2
fi

if [ -d /proc/self/fd ]; then
  echo "# lock held by a non-orch process: the line names its pid and command"
  bash -c 'exec 8>"$1"; flock 8; exec sleep 30' _ "$LOCK" &
  HOLDER=$!
  for _ in $(seq 1 50); do flock -n "$LOCK" -c true || break; sleep 0.1; done
  set +e
  bash "$SCRIPTS/orch.sh" "${ORCH_ARGS[@]}" >"$TMP/held.log" 2>&1
  rc=$?
  set -e
  assert_eq "$rc" "75" "second run exits 75 while the lock is held"
  assert_contains "$(cat "$TMP/held.log")" "holder pid $HOLDER (not an orch.sh): sleep 30" \
    "lock held line names the holder pid and command"
fi

summary
