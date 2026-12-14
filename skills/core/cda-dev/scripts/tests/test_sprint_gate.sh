#!/usr/bin/env bash
# Sprint gate: one verify-gate on integration/<run_id>, stub PRs, no default-branch merge.
set -euo pipefail
TROOT="$(cd "$(dirname "$0")" && pwd)"
SCRIPTS="$(cd "$TROOT/.." && pwd)"
source "$TROOT/helpers.sh"

TMP="$(mktemp -d)"
_ORIG_PATH="$PATH"
STUB_BASH="$(command -v bash)"
trap 'PATH="$_ORIG_PATH"; rm -rf "$TMP"' EXIT

init_repo() {
  local g="$1"
  mkdir -p "$g/scripts"
  cat >"$g/scripts/gate.sh" <<'EOF'
#!/bin/bash
printf 'x\n' >>"$GATE_LOG"
if [ -f BROKEN ]; then exit 1; fi
exit 0
EOF
  printf 'verify-gate: bash scripts/gate.sh\n' >"$g/AGENTS.md"
  printf 'base\n' >"$g/README"
  git -C "$g" init -q -b main
  git -C "$g" config user.email t@t
  git -C "$g" config user.name t
  git -C "$g" add -A
  git -C "$g" commit -qm init
}

# Commit the current tree on pr-$2 from main, then return to main.
pr_branch() {
  local g="$1" n="$2"
  git -C "$g" checkout -q -B "pr-$n" main
  git -C "$g" add -A
  git -C "$g" commit -qm "pr $n"
  git -C "$g" checkout -q main
}

install_gh() {
  local g="$1" log="$2" bin="$3"
  mkdir -p "$bin"
  cat >"$bin/gh" <<EOF
#!$STUB_BASH
printf '%s\n' "\$*" >>"$log"
case "\$*" in
  *"pr merge"*) exit 99 ;;
  *"pr view"*)
    pr=""
    for a in "\$@"; do
      case "\$a" in
        ''|*[!0-9]*) ;;
        *) pr="\$a" ;;
      esac
    done
    sha=\$(git -C "$g" rev-parse "pr-\$pr") || exit 1
    printf 'pr-%s %s\n' "\$pr" "\$sha"
    ;;
  *) exit 0 ;;
esac
EOF
  chmod +x "$bin/gh"
}

# stdout in $1, stderr in $2, exit code echoed.
run_gate() {
  local g="$1" id="$2" bin="$3" log="$4" err="$5"
  shift 5
  set +e
  PATH="$bin:$_ORIG_PATH" GATE_LOG="$log" ORCH_RUN_ID="$id" ORCH_MIN_FREE_GIB=0 \
    ORCH_TMUX=0 ORCH_PROGRESS=0 ORCH_GRAPH=0 \
    bash "$SCRIPTS/orch.sh" --repo "$g" --gate-batch "$@" >"$TMP/out" 2>"$err"
  local rc=$?
  set -e
  printf '%s\n' "$rc"
}

echo "# usage"
help="$(bash "$SCRIPTS/orch.sh" --help)"
assert_contains "$help" "--gate-batch" "help lists --gate-batch"
set +e
bash "$SCRIPTS/orch.sh" --gate-batch >"$TMP/no-pr.out" 2>"$TMP/no-pr.err"
rc_none=$?
bash "$SCRIPTS/orch.sh" --mode ready-pickup --gate-batch 1 >"$TMP/mix.out" 2>"$TMP/mix.err"
rc_mix=$?
bash "$SCRIPTS/orch.sh" --gate-batch 1 abc >"$TMP/bad.out" 2>"$TMP/bad.err"
rc_bad=$?
set -e
assert_eq "$rc_none" "2" "no PR exits 2"
assert_contains "$(cat "$TMP/no-pr.err")" "need --gate-batch" "no PR names the flag"
assert_eq "$rc_mix" "2" "--mode with --gate-batch exits 2"
assert_contains "$(cat "$TMP/mix.err")" "does not combine" "mode mix is refused"
assert_eq "$rc_bad" "2" "non-numeric PR exits 2"
assert_contains "$(cat "$TMP/bad.err")" "not a PR number" "bad token is named"

echo "# green: one gate, merge commits, default branch untouched"
G="$TMP/green"
LOG="$TMP/green-gh.log"
GATE="$TMP/green-gate.log"
BIN="$TMP/green-bin"
: >"$LOG"
init_repo "$G"
printf 'one\n' >"$G/one.txt"
pr_branch "$G" 1
printf 'two\n' >"$G/two.txt"
pr_branch "$G" 2
install_gh "$G" "$LOG" "$BIN"
sha1="$(git -C "$G" rev-parse pr-1)"
sha2="$(git -C "$G" rev-parse pr-2)"
main_before="$(git -C "$G" rev-parse main)"
rc="$(run_gate "$G" green1 "$BIN" "$GATE" "$TMP/green.err" 1 2)"
out="$(cat "$TMP/out")"
assert_eq "$rc" "0" "green batch exits 0"
assert_eq "$out" "$(printf 'integration: integration/green1\nverdict PR #1 pass\nverdict PR #2 pass')" "green verdicts"
assert_eq "$(wc -l <"$GATE" | tr -d '[:space:]')" "1" "verify-gate ran once"
assert_eq "$(git -C "$G" rev-parse main)" "$main_before" "main is not merged"
assert_eq "$(git -C "$G" branch --show-current)" "main" "stays on the current branch"
assert_eq "$(git -C "$G" rev-parse integration/green1^2)" "$sha2" "tip merge is PR 2"
assert_eq "$(git -C "$G" rev-parse integration/green1^1^2)" "$sha1" "first merge is PR 1"
assert_eq "$(git -C "$G" worktree list | wc -l | tr -d '[:space:]')" "1" "worktree removed"
if grep -q 'pr merge' "$LOG"; then
  FAILS=$((FAILS + 1))
  printf 'FAIL gh pr merge must not run\n' >&2
else
  PASSES=$((PASSES + 1))
fi
assert_contains "$(cat "$LOG")" "pr view" "resolves PR heads with gh"

echo "# dry-run does not merge or verify"
: >"$GATE"
set +e
PATH="$BIN:$_ORIG_PATH" GATE_LOG="$GATE" ORCH_RUN_ID=dry1 ORCH_MIN_FREE_GIB=0 \
  ORCH_TMUX=0 ORCH_PROGRESS=0 ORCH_GRAPH=0 \
  bash "$SCRIPTS/orch.sh" --repo "$G" --dry-run --gate-batch 9 8 >"$TMP/dry.out" 2>"$TMP/dry.err"
rc_dry=$?
set -e
assert_eq "$rc_dry" "0" "dry-run exits 0"
assert_contains "$(cat "$TMP/dry.out")" "gate-batch branch=integration/dry1 prs=9 8" "dry-run plan"
if [ -e "$GATE" ] && [ -s "$GATE" ]; then
  FAILS=$((FAILS + 1))
  printf 'FAIL dry-run must not run verify-gate\n' >&2
else
  PASSES=$((PASSES + 1))
fi
if git -C "$G" show-ref --verify --quiet refs/heads/integration/dry1; then
  FAILS=$((FAILS + 1))
  printf 'FAIL dry-run must not create the branch\n' >&2
else
  PASSES=$((PASSES + 1))
fi

echo "# red: failing PR named, the others pass"
R="$TMP/red"
RLOG="$TMP/red-gh.log"
RGATE="$TMP/red-gate.log"
RBIN="$TMP/red-bin"
: >"$RLOG"
init_repo "$R"
printf 'a\n' >"$R/a.txt"
pr_branch "$R" 1
printf 'boom\n' >"$R/BROKEN"
pr_branch "$R" 2
printf 'c\n' >"$R/c.txt"
pr_branch "$R" 3
install_gh "$R" "$RLOG" "$RBIN"
rc="$(run_gate "$R" red1 "$RBIN" "$RGATE" "$TMP/red.err" 1 2 3)"
out="$(cat "$TMP/out")"
runs="$(wc -l <"$RGATE" | tr -d '[:space:]')"
assert_eq "$rc" "1" "red batch exits 1"
assert_eq "$out" "$(printf 'integration: integration/red1\nverdict PR #1 pass\nverdict PR #2 fail\nverdict PR #3 pass')" "red verdicts"
if [ "$runs" -ge 2 ] && [ "$runs" -le 6 ]; then
  PASSES=$((PASSES + 1))
else
  FAILS=$((FAILS + 1))
  printf 'FAIL bisect should run the gate more than once (got %s)\n' "$runs" >&2
fi
if grep -q 'pr merge' "$RLOG"; then
  FAILS=$((FAILS + 1))
  printf 'FAIL red path must not merge\n' >&2
else
  PASSES=$((PASSES + 1))
fi

echo "# conflict names the pair and skips the gate"
C="$TMP/conflict"
CLOG="$TMP/conflict-gh.log"
CGATE="$TMP/conflict-gate.log"
CBIN="$TMP/conflict-bin"
: >"$CLOG"
init_repo "$C"
printf 'left\n' >"$C/README"
pr_branch "$C" 1
printf 'other\n' >"$C/other.txt"
pr_branch "$C" 2
printf 'right\n' >"$C/README"
pr_branch "$C" 3
install_gh "$C" "$CLOG" "$CBIN"
rc="$(run_gate "$C" conf1 "$CBIN" "$CGATE" "$TMP/conflict.err" 1 2 3)"
assert_eq "$rc" "3" "conflict exits 3"
assert_eq "$(cat "$TMP/out")" "" "conflict prints no verdicts"
assert_contains "$(cat "$TMP/conflict.err")" "conflict: PR #1 #3" "pair is PR 1 and PR 3"
if [ -s "$CGATE" ]; then
  FAILS=$((FAILS + 1))
  printf 'FAIL conflict must not run verify-gate\n' >&2
else
  PASSES=$((PASSES + 1))
fi
if git -C "$C" show-ref --verify --quiet refs/heads/integration/conf1; then
  FAILS=$((FAILS + 1))
  printf 'FAIL conflict must not leave the integration branch\n' >&2
else
  PASSES=$((PASSES + 1))
fi

echo "# two-PR conflict"
C2="$TMP/conflict2"
init_repo "$C2"
printf 'left\n' >"$C2/README"
pr_branch "$C2" 1
printf 'right\n' >"$C2/README"
pr_branch "$C2" 2
install_gh "$C2" "$TMP/c2-gh.log" "$TMP/c2-bin"
rc="$(run_gate "$C2" conf2 "$TMP/c2-bin" "$TMP/c2-gate.log" "$TMP/c2.err" 1 2)"
assert_eq "$rc" "3" "two-PR conflict exits 3"
assert_contains "$(cat "$TMP/c2.err")" "conflict: PR #1 #2" "pair is the two PRs"

echo "# red base is not blamed on a PR"
B="$TMP/base"
init_repo "$B"
printf 'verify-gate: exit 1\n' >"$B/AGENTS.md"
git -C "$B" add AGENTS.md
git -C "$B" commit -qm 'gate fails'
printf 'a\n' >"$B/a.txt"
pr_branch "$B" 1
printf 'b\n' >"$B/b.txt"
pr_branch "$B" 2
install_gh "$B" "$TMP/base-gh.log" "$TMP/base-bin"
rc="$(run_gate "$B" base1 "$TMP/base-bin" "$TMP/base-gate.log" "$TMP/base.err" 1 2)"
assert_eq "$rc" "1" "red base exits 1"
assert_eq "$(cat "$TMP/out")" "$(printf 'integration: integration/base1\nverdict PR #1 unknown\nverdict PR #2 unknown')" "base failure is unknown"
assert_contains "$(cat "$TMP/base.err")" "gate: base failed" "base failure is named"

echo "# fetch a head that is not in the local repo"
ORIGIN="$TMP/origin.git"
SEED="$TMP/seed"
LOCAL="$TMP/local"
git init -q --bare -b main "$ORIGIN"
git init -q -b main "$SEED"
git -C "$SEED" config user.email t@t
git -C "$SEED" config user.name t
mkdir -p "$SEED/scripts"
cat >"$SEED/scripts/gate.sh" <<'EOF'
#!/bin/bash
printf 'x\n' >>"$GATE_LOG"
exit 0
EOF
printf 'verify-gate: bash scripts/gate.sh\n' >"$SEED/AGENTS.md"
printf 'base\n' >"$SEED/README"
git -C "$SEED" add -A
git -C "$SEED" commit -qm init
git -C "$SEED" remote add origin "$ORIGIN"
git -C "$SEED" push -q origin main
git -C "$SEED" checkout -q -b pr-9
printf 'nine\n' >"$SEED/nine.txt"
git -C "$SEED" add nine.txt
git -C "$SEED" commit -qm 'pr 9'
git -C "$SEED" push -q origin pr-9
git clone -q --no-local --single-branch --branch main "$ORIGIN" "$LOCAL"
nine="$(git --git-dir="$ORIGIN" rev-parse pr-9)"
mkdir -p "$TMP/fetch-bin"
cat >"$TMP/fetch-bin/gh" <<EOF
#!$STUB_BASH
printf '%s\n' "\$*" >>"$TMP/fetch-gh.log"
case "\$*" in
  *"pr view"*) printf 'pr-9 %s\n' "$nine" ;;
  *) exit 0 ;;
esac
EOF
chmod +x "$TMP/fetch-bin/gh"
if git -C "$LOCAL" cat-file -e "${nine}^{commit}" 2>/dev/null; then
  FAILS=$((FAILS + 1))
  printf 'FAIL fixture oid should not be local yet\n' >&2
else
  PASSES=$((PASSES + 1))
fi
rc="$(run_gate "$LOCAL" fetch1 "$TMP/fetch-bin" "$TMP/fetch-gate.log" "$TMP/fetch.err" 9)"
assert_eq "$rc" "0" "fetched PR passes the gate"
assert_contains "$(cat "$TMP/out")" "verdict PR #9 pass" "fetched PR verdict"
assert_eq "$(git -C "$LOCAL" rev-parse integration/fetch1^2)" "$nine" "integration contains the fetched commit"

summary
