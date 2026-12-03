#!/usr/bin/env bash
# shellcheck shell=bash
# Source-only library (no main).

_orch_extract_agents_verify() {
  local file="$1"
  [ -f "$file" ] || return 1
  local match
  # 0. fenced block under a "Verify" heading (`## … Verify …` or `**Verify …**`)
  #    wins over a trailing `verify:` line (ADR-006): the block is the real suite.
  #    Comment lines are dropped so the pr-fix allowlist matches the command (#381).
  match="$(awk '
    /^(#+ |\*\*).*Verify/ { seen = 1; next }
    seen && /^```/ { if (in_fence) exit; in_fence = 1; next }
    in_fence { print }
  ' "$file" | sed -e '/^[[:space:]]*$/d' -e '/^[[:space:]]*#/d' || true)"
  if [ -n "$match" ]; then
    printf '%s\n' "$match"
    return 0
  fi
  # 1. line like "verify: <cmd>" (case-insensitive)
  match="$(grep -m 1 -Ei '^[[:space:]]*(-[[:space:]]*)?verify[[:space:]]*:' "$file" | head -n 1 || true)"
  if [ -n "$match" ]; then
    local cmd
    cmd="$(echo "$match" | sed -E 's/^[[:space:]]*(-[[:space:]]*)?verify[[:space:]]*:[[:space:]]*//I' | tr -d '`' | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//')"
    if [ -n "$cmd" ]; then
      printf '%s\n' "$cmd"
      return 0
    fi
  fi
  # 2. command inside fenced code block (``` ... ```)
  match="$(awk '/^```/ { in_fence = !in_fence; next } in_fence && /(nix develop|npm test|pnpm test)/ { gsub(/^[ \t]+|[ \t]+$/, ""); print; exit }' "$file" || true)"
  if [ -n "$match" ]; then
    printf '%s\n' "$match"
    return 0
  fi
  # 3. inline fenced `nix develop...`, `npm test`, or `pnpm test`
  match="$(grep -m 1 -oE '`(nix develop[^`]*|npm test|pnpm test)`' "$file" | head -n 1 | tr -d '`' || true)"
  if [ -n "$match" ]; then
    printf '%s\n' "$match"
    return 0
  fi
  return 1
}

orch_resolve_verify() {
  local dir="$1"
  if [ -n "${ORCH_VERIFY:-}" ]; then
    printf '%s\n' "$ORCH_VERIFY"
    return 0
  fi
  if [ -f "$dir/AGENTS.md" ]; then
    local agents_cmd
    if agents_cmd="$(_orch_extract_agents_verify "$dir/AGENTS.md")" && [ -n "$agents_cmd" ]; then
      printf '%s\n' "$agents_cmd"
      return 0
    fi
  fi
  if [ -f "$dir/flake.nix" ] || [ -f "$dir/.envrc" ]; then
    if [ -f "$dir/package.json" ]; then
      printf 'nix develop -c npm test\n'
      return 0
    fi
    if [ -f "$dir/Makefile" ]; then
      printf 'nix develop -c make test\n'
      return 0
    fi
  fi
  if [ -f "$dir/pnpm-lock.yaml" ]; then
    printf 'pnpm test\n'
    return 0
  fi
  if [ -f "$dir/package.json" ]; then
    printf 'npm test\n'
    return 0
  fi
  if [ -f "$dir/Makefile" ]; then
    printf 'make test\n'
    return 0
  fi
  if [ -f "$dir/Cargo.toml" ]; then
    printf 'cargo test\n'
    return 0
  fi
  # Fail closed (ADR-006): no command → caller blocks. `orch: allow-no-verify` in
  # the issue body (orch.sh exports ORCH_ALLOW_NO_VERIFY=1) keeps the old `true`.
  if [ "${ORCH_ALLOW_NO_VERIFY:-0}" = "1" ]; then
    printf 'orch_resolve_verify: no verify command; allow-no-verify set, using true\n' >&2
    printf 'true\n'
    return 0
  fi
  printf "orch_resolve_verify: no verify command found (add 'orch: allow-no-verify' to the issue body, or set ORCH_VERIFY)\n" >&2
  return 1
}

# Reason string shared by every caller that blocks on a missing verify command
# (exported: workers run under `bash -c`).
export ORCH_NO_VERIFY_REASON="verify: no command (add 'orch: allow-no-verify' to the issue body to skip)"

# Write <prompt> + the last 40 lines of a failed verify log to <wt>/.orch/worker-prompt-retry.md
# and print that path, so the retry agent sees why verify failed (ADR-006).
orch_verify_retry_prompt() {
  local prompt="$1" wt="$2" log="$3"
  local dest="$wt/.orch/worker-prompt-retry.md"
  {
    cat "$prompt"
    printf '\n\n## Previous verify output (failed)\n\n```\n'
    tail -n 40 "$log" 2>/dev/null
    printf '```\n'
  } >"$dest"
  printf '%s\n' "$dest"
}

# Same for a failed grounding verifier: <prompt> + the tail of .orch/verifier-fail.
orch_verifier_retry_prompt() {
  local prompt="$1" wt="$2"
  local dest="$wt/.orch/worker-prompt-retry.md"
  {
    cat "$prompt"
    printf '\n\n## Previous verifier findings (grounding failed)\n\n```\n'
    tail -n 40 "$wt/.orch/verifier-fail" 2>/dev/null
    printf '```\n'
  } >"$dest"
  printf '%s\n' "$dest"
}

# Allowlist for untrusted trees (pr-fix). Free-form AGENTS.md verify is refused.
_orch_verify_is_allowed() {
  case "$1" in
    true|npm\ test|pnpm\ test|make\ test|cargo\ test) return 0 ;;
    "nix develop -c npm test"|"nix develop -c pnpm test"|"nix develop -c make test"|"nix develop -c cargo test") return 0 ;;
    # Repo-standard suite (AGENTS.md): fixed path, not free-form eval.
    "nix develop -c bash scripts/verify.sh"|"bash scripts/verify.sh") return 0 ;;
    *) return 1 ;;
  esac
}

orch_run_verify() {
  local dir="$1"
  local cmd
  cmd="$(orch_resolve_verify "$dir")" || return 1
  if [ "${ORCH_VERIFY_TRUST:-trusted}" = "untrusted" ]; then
    if ! _orch_verify_is_allowed "$cmd"; then
      printf 'orch_run_verify: refusing non-allowlisted verify (untrusted): %s\n' "$cmd" >&2
      printf 'orch_run_verify: set ORCH_VERIFY to an allowlisted command if needed\n' >&2
      return 1
    fi
  fi
  # set -e: a multi-line Verify block must fail on its first failing command.
  (cd "$dir" && set -e && eval "$cmd")
}

# Map a ci-local step name to an infra class, or product when the step is a test.
_orch_verify_step_class() {
  local n
  n="$(printf '%s' "$1" | tr '[:upper:]' '[:lower:]' | tr '_-' '  ')"
  n="$(printf '%s' "$n" | sed -E 's/[[:space:]]+/ /g; s/^ //; s/ $//')"
  case "$n" in
    "lab up") printf 'lab-up\n' ;;
    "lab down") printf 'lab-down\n' ;;
    compose|"docker compose"|"podman compose") printf 'compose\n' ;;
    *) printf 'product\n' ;;
  esac
}

# The verify command is the failing step only when it is that one step.
# A suite (newlines, &&, ;) stays product: the log names the step (ADR-020).
_orch_verify_cmd_class() {
  local c="$1"
  case "$c" in
    *$'\n'*|*'&&'*|*';'*) printf 'product\n'; return 0 ;;
  esac
  c="${c#"${c%%[![:space:]]*}"}"
  case "$c" in
    "bash "*|"sh "*) c="${c#* }" ;;
  esac
  case "$c" in
    lab/up.sh|lab/up.sh\ *|*/lab/up.sh|*/lab/up.sh\ *) printf 'lab-up\n' ;;
    lab/down.sh|lab/down.sh\ *|*/lab/down.sh|*/lab/down.sh\ *) printf 'lab-down\n' ;;
    "podman compose"*|"docker compose"*|"podman-compose"*|"docker-compose"*) printf 'compose\n' ;;
    *) printf 'product\n' ;;
  esac
}

# Class of a non-zero verify. Prints lab-up, lab-down, compose, containers,
# daemon, or product. Empty or unreadable log is product. A named product step
# stays product even when the log mentions a runtime. Unknown text is product.
# Args: command log-path
orch_verify_failure_class() {
  local cmd="$1" log="$2" line name
  if [ ! -r "$log" ] || [ ! -s "$log" ]; then
    printf 'product\n'
    return 0
  fi
  line="$(grep -E 'step "[^"]+" failed' "$log" | tail -n 1 || true)"
  if [ -n "$line" ]; then
    name="$(printf '%s\n' "$line" | sed -n 's/.*step "\([^"]*\)" failed.*/\1/p')"
    _orch_verify_step_class "$name"
    return 0
  fi
  # ci-local summary line ("FAIL  lab up (3s)"), not a test runner's "FAIL path".
  line="$(grep -E '^FAIL  .+ \([0-9]+s\)$' "$log" | tail -n 1 || true)"
  if [ -n "$line" ]; then
    name="$(printf '%s\n' "$line" | sed -E 's/^FAIL  //; s/ \([0-9]+s\)$//')"
    _orch_verify_step_class "$name"
    return 0
  fi
  # The failing step is a test. Do not read runtime words inside it.
  if grep -E -q 'test result: FAILED|assertion failed|AssertionError|panicked at|^FAIL [^ ]' "$log"; then
    printf 'product\n'
    return 0
  fi
  if grep -E -q 'Cannot connect to the Docker daemon|Is the docker daemon running|cannot connect to Podman|cannot connect to the Podman socket|failed to connect to the docker daemon' "$log"; then
    printf 'daemon\n'
    return 0
  fi
  if grep -E -q 'No such container|no such container|no container with name or ID' "$log"; then
    printf 'containers\n'
    return 0
  fi
  if grep -E -q 'failed to start containers:|executing .*compose.*exit status|error while interpolating services' "$log"; then
    printf 'compose\n'
    return 0
  fi
  _orch_verify_cmd_class "$cmd"
}
