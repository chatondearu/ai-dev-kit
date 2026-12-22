#!/usr/bin/env bash
# shellcheck shell=bash
set -euo pipefail

# Hermetic: drop harness-exported ORCH_* so unit tests see a clean process.
# Individual tests re-export what they need (ORCH_TMUX, ORCH_ALLOW_NO_CHECKS, …).
while IFS= read -r _orch_k; do
  unset "$_orch_k" 2>/dev/null || true
done < <(env | awk -F= '/^ORCH_/ { print $1 }')
unset _orch_k
# No parent-CLI inheritance in tests (ADR-010): no env markers, ps walk disabled.
unset CLAUDECODE CODEX_THREAD_ID CODEX_SESSION_ID CURSOR_INVOKED_AS
export ORCH_PS=false
# Headless by default in unit tests (production default is ORCH_TMUX=1).
export ORCH_TMUX=0
# Fixture repos live under mktemp. /tmp is often a tmpfs smaller than the
# 40 GiB production guard (ADR-017). Tests of the guard set the threshold.
export ORCH_MIN_FREE_GIB=0
# Stub agents have no ADR-019 boundary (orch_agent_boundary); test_agents.sh unsets this.
export ORCH_UNGUARDED=1
# Never write live cdamux state or the live orch inbox (#361 / ADR-011).
# Tests that need a specific home or id re-export after sourcing.
export CDAMUX_HOME="$(mktemp -d)"
unset CDAMUX_AGENT_ID
# Never read or write the live Claude config (trust preflight, #531). A test that starts
# claude in a linked worktree trusts its repo with orch_test_trust_claude.
export CLAUDE_CONFIG_DIR="$CDAMUX_HOME/claude"
mkdir -p "$CLAUDE_CONFIG_DIR"

# Mark folders $@ as trusted in the test Claude config.
orch_test_trust_claude() {
  local cfg="$CLAUDE_CONFIG_DIR/.claude.json" d
  [ -f "$cfg" ] || echo '{}' >"$cfg"
  for d in "$@"; do
    jq --arg p "$(cd "$d" && pwd -P)" '.projects[$p].hasTrustDialogAccepted = true' "$cfg" >"$cfg.tmp" && mv "$cfg.tmp" "$cfg"
  done
}
# The worker guard binary orch.sh names in Claude settings (PRD-533): CDA_HOOK when it is
# one (verify.sh builds it), else a stub that blocks every call. Tests of the guard itself
# use orch_test_real_cda_hook.
_ORCH_TEST_HOOK_STUB=""
if [ ! -x "${CDA_HOOK:-}" ]; then
  printf '#!/bin/sh\nexit 2\n' >"$CDAMUX_HOME/cda-hook" && chmod +x "$CDAMUX_HOME/cda-hook"
  export CDA_HOOK="$CDAMUX_HOME/cda-hook"
  _ORCH_TEST_HOOK_STUB=1
fi

# Print the path of a built cda-hook (CDA_HOOK when real, else cargo build in the kit's
# cdamux workspace); fails when it cannot be built.
orch_test_real_cda_hook() {
  local kit t
  if [ -z "$_ORCH_TEST_HOOK_STUB" ]; then
    printf '%s\n' "$CDA_HOOK"; return 0
  fi
  kit="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../../.." && pwd -P)"
  (cd "$kit/cdamux" && cargo build -q -p cda-hook) >&2 || return 1
  # A relative CARGO_TARGET_DIR is relative to cdamux/, where cargo ran.
  t="$(cd "$kit/cdamux" && cd "${CARGO_TARGET_DIR:-target}" && pwd -P)" || return 1
  printf '%s\n' "$t/debug/cda-hook"
}

FAILS=0
PASSES=0

assert_eq() {
  local got="$1" want="$2" msg="${3:-}"
  if [ "$got" = "$want" ]; then
    PASSES=$((PASSES + 1))
  else
    FAILS=$((FAILS + 1))
    printf 'FAIL %s\n  got:  %s\n  want: %s\n' "$msg" "$got" "$want" >&2
  fi
}

assert_contains() {
  local hay="$1" needle="$2" msg="${3:-}"
  if [[ "$hay" == *"$needle"* ]]; then
    PASSES=$((PASSES + 1))
  else
    FAILS=$((FAILS + 1))
    printf 'FAIL %s\n  missing: %s\n  in: %s\n' "$msg" "$needle" "$hay" >&2
  fi
}

assert_file() {
  local path="$1" msg="${2:-file exists}"
  if [ -e "$path" ]; then
    PASSES=$((PASSES + 1))
  else
    FAILS=$((FAILS + 1))
    printf 'FAIL %s: %s\n' "$msg" "$path" >&2
  fi
}

summary() {
  printf 'passes=%s fails=%s\n' "$PASSES" "$FAILS"
  [ "$FAILS" -eq 0 ]
}

# Print $PATH with commands $2.. hidden; $1 is a scratch dir. A dir holding one of
# them is mirrored without them, not dropped: NixOS sw/bin mixes them with coreutils.
orch_test_path_without() {
  local scratch="$1" out="" d n i=0
  shift
  local IFS=:
  for d in $PATH; do
    [ -n "$d" ] || continue
    for n in "$@"; do
      [ -x "$d/$n" ] || continue
      i=$((i + 1))
      mkdir -p "$scratch/.path$i"
      ln -s "$d"/* "$scratch/.path$i/" 2>/dev/null || true
      for n in "$@"; do rm -f "$scratch/.path$i/$n"; done
      d="$scratch/.path$i"
      break
    done
    out="${out:+$out:}$d"
  done
  printf '%s\n' "$out"
}

# Install a stub `cdamux` under $1/bin that writes $CDAMUX_HOME like the real CLI.
# Prepends that bin to PATH. Used by graph/progress hard-cut tests (#252).
orch_test_stub_cdamux() {
  local root="$1"
  mkdir -p "$root/bin"
  cat >"$root/bin/cdamux" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
case "${1:-}" in
  state)
    shift
    cmd="${1:-}"; shift || true
    kind="${1:-}"; id="${2:-}"; json="${3:-}"
    dir="${CDAMUX_HOME:?}/$kind"
    case "$cmd" in
      set)
        mkdir -p "$dir"
        if [ "$kind" = runs ] && [ "${CDAMUX_STUB_SLEEP_RUNS:-}" = invert ]; then
          n="$(printf '%s' "$json" | jq '.nodes | length' 2>/dev/null || echo 0)"
          sleep "$(awk -v n="$n" 'BEGIN { s = 0.20 - n * 0.02; if (s < 0.02) s = 0.02; printf "%.3f", s }')"
        fi
        printf '%s\n' "$json" >"$dir/${id}.json"
        ;;
      append)
        mkdir -p "$dir"
        f="$dir/${id}.json"
        if [ -f "$f" ] && command -v jq >/dev/null 2>&1; then
          jq -c --argjson p "$json" '. * $p' "$f" >"$f.tmp" && mv "$f.tmp" "$f"
        else
          printf '%s\n' "$json" >"$f"
        fi
        ;;
      get)
        f="$dir/${id}.json"
        [ -f "$f" ] || { echo "not found" >&2; exit 1; }
        cat "$f"
        ;;
      *) echo "stub: unknown state $cmd" >&2; exit 2;;
    esac
    ;;
  msg)
    shift
    [ "${1:-}" = send ] || { echo "stub: only msg send" >&2; exit 2; }
    shift
    to="" from="" kind="" ref="" text=""
    while [ $# -gt 0 ]; do
      case "$1" in
        --to) to="${2:-}"; shift 2;;
        --from) from="${2:-}"; shift 2;;
        --kind) kind="${2:-}"; shift 2;;
        --ref) ref="${2:-}"; shift 2;;
        --) shift; break;;
        -*) echo "stub: unknown msg flag $1" >&2; exit 2;;
        *) text="$1"; shift; break;;
      esac
    done
    [ -n "$to" ] && [ -n "$kind" ] && [ -n "$text" ] || { echo "stub: msg send needs --to --kind text" >&2; exit 2; }
    [ -n "$from" ] || from="${CDAMUX_AGENT_ID:-a-stub}"
    mkdir -p "${CDAMUX_HOME:?}/inbox"
    if command -v jq >/dev/null 2>&1; then
      jq -cn \
        --arg id "m-stub$(date +%s)" \
        --arg from "$from" --arg to "$to" --arg kind "$kind" \
        --arg text "$text" --arg ref "$ref" \
        '{id:$id,ts:1,from:$from,to:$to,kind:$kind,text:$text}
         + (if $ref=="" then {} else {ref:$ref} end)' \
        >>"$CDAMUX_HOME/inbox/${to}.jsonl"
    else
      printf '{"from":"%s","to":"%s","kind":"%s","text":"%s"}\n' \
        "$from" "$to" "$kind" "$text" >>"$CDAMUX_HOME/inbox/${to}.jsonl"
    fi
    echo m-stub1
    ;;
  log)
    shift
    [ "${1:-}" = append ] || { echo "stub: only log append" >&2; exit 2; }
    shift
    # Record the call; the real appender is covered by cdamux-cli/tests/log_cli.rs.
    mkdir -p "${CDAMUX_HOME:?}/log"
    printf '%s\n' "$*" >>"$CDAMUX_HOME/log/stub-append.log"
    ;;
  run)
    # `run cleanup --repo R --apply NAME...`: orch.sh's worktree removal; the real one is
    # covered by cdamux-cli/tests/run_headless_cleanup_cli.rs.
    shift
    [ "${1:-}" = cleanup ] || { echo "stub: only run cleanup" >&2; exit 2; }
    shift
    repo="." names=()
    while [ $# -gt 0 ]; do
      case "$1" in
        --repo) repo="${2:-}"; shift 2;;
        --apply) shift;;
        *) names+=("$1"); shift;;
      esac
    done
    for n in ${names[@]+"${names[@]}"}; do
      git -C "$repo" worktree remove --force "$repo/.orch/worktrees/$n" 2>/dev/null \
        && echo "removed $repo/.orch/worktrees/$n"
    done
    ;;
  *) echo "stub: only state|msg|log|run cleanup" >&2; exit 2;;
esac
EOF
  chmod +x "$root/bin/cdamux"
  export PATH="$root/bin:$PATH"
}
