#!/usr/bin/env bash
# Flag table of the cdamux shims (ADR-033 decision 8): old argv -> cdamux argv, the
# exit code is cdamux's, and a missing cdamux exits 2.
set -euo pipefail
TROOT="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=helpers.sh
source "$TROOT/helpers.sh"
SCRIPTS="$(cd "$TROOT/.." && pwd)"

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
# Prints its argv and the flag-mapped env, then exits $FAKE_RC.
cat >"$TMP/cdamux" <<'EOF'
#!/usr/bin/env bash
# The shims' version probe.
[ "${1:-}" != help ] || { echo "headless allow-paths"; exit 0; }
printf '%s' "$*"
[ -z "${ORCH_MAX_PARALLEL:-}" ] || printf ' [max=%s]' "$ORCH_MAX_PARALLEL"
[ -z "${ORCH_MAX_ITER:-}" ] || printf ' [iter=%s]' "$ORCH_MAX_ITER"
echo
exit "${FAKE_RC:-0}"
EOF
chmod +x "$TMP/cdamux"
# The built binary (scripts/verify.sh exports it): the table is also parsed by it, below.
REAL="${CDAMUX_BIN:-}"
export CDAMUX_BIN="$TMP/cdamux"
unset ORCH_MAX_PARALLEL ORCH_MAX_ITER

# A repo that is no git repo, with nothing of the host: no gh, no agent, no config.
mkdir -p "$TMP/lab/repo" "$TMP/lab/home" "$TMP/lab/bin"
printf '#!/usr/bin/env bash\nexit 1\n' >"$TMP/lab/bin/gh"
chmod +x "$TMP/lab/bin/gh"
echo task >"$TMP/lab/repo/t.md"

# assert_parses <cdamux argv>: clap and the usage checks of the real binary accept it.
assert_parses() {
  local argv="${1%% \[*}" rc=0
  [ -n "$REAL" ] || return 0
  case " $argv " in *" --sandbox "*) return 0 ;; esac # refused on purpose, exit 2
  # shellcheck disable=SC2086 # the table argv has no spaces inside a word
  (cd "$TMP/lab/repo" && env HOME="$TMP/lab/home" CDAMUX_HOME="$TMP/lab/home" XDG_CONFIG_HOME="$TMP/lab/home" \
    PATH="$TMP/lab/bin:$PATH" ORCH_AGENT=true ORCH_QUEUE_WAIT_SECS=1 ORCH_PR_FIX_PROMPT=/dev/null \
    timeout 60 "$REAL" ${argv//\/r/$TMP\/lab\/repo}) >/dev/null 2>&1 || rc=$?
  assert_eq "$([ "$rc" != 2 ] && [ "$rc" != 124 ] && echo parsed || echo "rc=$rc")" "parsed" "cdamux takes: $argv"
}

# script | old argv | cdamux argv
while IFS='|' read -r script old want; do
  # shellcheck disable=SC2086 # the table argv has no spaces inside a word
  got="$(bash "$SCRIPTS/$script" $old)"
  assert_eq "$got" "$want" "$script $old"
  assert_parses "$want"
done <<'EOF'
merge-lock.sh|--repo /r merge https://github.com/o/r/pull/88/|merge --repo /r --allow-paths any 88
orch.sh|--mode pr-fix --pr https://github.com/o/r/pull/88/|run --mode pr-fix --pr 88
orch-lock-retry.sh|--mode pr-fix --pr https://github.com/o/r/pull/5/|run --queue --mode pr-fix --pr 5
orch.sh|--repo /r --gate-batch 9 --agent x|run gate-batch --repo /r --agent x 9
merge-lock.sh|--repo /r merge 88|merge --repo /r --allow-paths any 88
merge-lock.sh|merge 88|merge --repo . --allow-paths any 88
merge-lock.sh|--repo /r -- git status|merge --repo /r -- git status
merge-lock.sh|--help|merge --repo . --help
orch-auto.sh|--repo /r --dry-run|run --watch --once --repo /r --dry-run
orch-auto.sh|--repo /r|run --watch --once --repo /r
orch-auto.sh|--max-parallel 2|run --watch --once [max=2]
orch-auto.sh|--help|run --watch --once --help
orch-lock-retry.sh|--repo /r --mode pr-fix --pr 5|run --queue --repo /r --mode pr-fix --pr 5
orch-lock-retry.sh|--repo /r --issue 3 --agent x --max-iter 2 --fail-fast|run --queue --repo /r --issue 3 --agent x --fail-fast [iter=2]
orch-lock-retry.sh|--repo /r --no-progress --no-graph --issue 3|run --queue --repo /r --issue 3
orch-lock-retry.sh|--drain 20261211T101010Z-0000abcd --repo /r|run drain --job 20261211T101010Z-0000abcd --repo /r
orch-lock-retry.sh|--repo /r --mode ready-pickup --issue 12 --issue 15|run --queue --repo /r --issue 12 --issue 15
orch.sh|--repo /r --mode drain --help|run drain --help
orch.sh|--mode drain -h|run drain --help
orch-cleanup.sh|--repo /r|run cleanup --repo /r
orch-cleanup.sh|--repo /r --apply a b|run cleanup --repo /r --apply a b
orch-cleanup.sh|--dry-run|run cleanup --dry-run
orch.sh|--repo /r --mode ready-pickup --issue 12 --issue 15|run --repo /r --issue 12 --issue 15
orch.sh|--mode ready-pickup --issue 12 --dry-run|run --issue 12 --dry-run
orch.sh|--mode ready-pickup --issue card-ok --agent x --fail-fast --force-clean|run --issue card-ok --agent x --fail-fast --force-clean
orch.sh|--mode ready-pickup --issue 7 --graph-plan p.json --dry-run|run --issue 7 --graph-plan p.json --dry-run
orch.sh|--mode ready-pickup --issue 1 --max-parallel 2 --max-iter 4 --no-progress --no-graph|run --issue 1 [max=2] [iter=4]
orch.sh|--mode pr-fix --pr 88|run --mode pr-fix --pr 88
orch.sh|--mode pr-fix --pr 88 --sandbox|run --mode pr-fix --pr 88 --sandbox
orch.sh|--repo /r --mode pr-fix --pr https://github.com/o/r/pull/88|run --mode pr-fix --repo /r --pr 88
orch.sh|--repo /r --mode drain|run drain --repo /r
orch.sh|--repo /r --gate-batch 12 15 18|run gate-batch --repo /r 12 15 18
orch.sh|--repo /r --dry-run --gate-batch 9 8|run gate-batch --repo /r --dry-run 9 8
orch.sh|--mode ready-pickup --issue 1 --help|run --issue 1 --help
orch.sh|--help|run --help
headless.sh|--repo /r --prompt fix --max-iter 3 --dry-run|run --mode headless --repo /r --prompt fix --max-iter 3 --dry-run
headless.sh|--prompt-file t.md --agent x|run --mode headless --prompt-file t.md --agent x
headless.sh|--sandbox --prompt p|run --mode headless --sandbox --prompt p
EOF

for script in merge-lock.sh orch-auto.sh orch-lock-retry.sh orch-cleanup.sh headless.sh orch.sh; do
  argv=(--repo /r)
  [ "$script" != merge-lock.sh ] || argv+=(merge 1)
  [ "$script" != orch.sh ] || argv+=(--mode ready-pickup --issue 1)
  rc=0; FAKE_RC=75 bash "$SCRIPTS/$script" "${argv[@]}" >/dev/null || rc=$?
  assert_eq "$rc" "75" "$script keeps the exit code of cdamux"
  rc=0; out="$(CDAMUX_BIN="$TMP/absent" bash "$SCRIPTS/$script" "${argv[@]}" 2>&1)" || rc=$?
  assert_eq "$rc" "2" "$script without cdamux exits 2"
  assert_contains "$out" "cdamux not found" "$script names what is missing"
  rc=0; bash "$SCRIPTS/$script" --bogus >/dev/null 2>&1 || rc=$?
  assert_eq "$rc" "2" "$script unknown flag exits 2"
  lines="$(wc -l <"$SCRIPTS/$script" | tr -d ' ')"
  [ "$lines" -lt 40 ] && PASSES=$((PASSES + 1)) || { FAILS=$((FAILS + 1)); echo "FAIL $script has $lines lines" >&2; }
done

rc=0; out="$(bash "$SCRIPTS/orch.sh" --repo /r --mode drain --dry-run)" || rc=$?
assert_eq "$rc $out" "0 drain: nothing to plan in --dry-run" "orch.sh drain --dry-run starts nothing"
for bad in "--repo /r" "--gate-batch 1 --mode ready-pickup" "--mode bogus" "--mode drain --sandbox" \
  "--mode drain --issue 3" "--mode drain --dry-run --fail-fast"; do
  rc=0; bash "$SCRIPTS/orch.sh" $bad >/dev/null 2>&1 || rc=$?
  assert_eq "$rc" "2" "orch.sh $bad exits 2"
done
rc=0; out="$(CDAMUX_BIN="$TMP/absent" bash "$SCRIPTS/orch.sh" --mode intake 2>&1)" || rc=$?
assert_eq "$rc" "0" "orch.sh intake needs no cdamux"
assert_contains "$out" "skill-driven" "orch.sh intake explains itself"

summary
