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

# Map a verify role to a level. Anything other than pr or gate is slice, so a
# worker (and a typo) never selects the merge gate.
_orch_verify_role_level() {
  case "$1" in
    pr) printf 'pr\n' ;;
    gate|merge) printf 'gate\n' ;;
    *) printf 'slice\n' ;;
  esac
}

# Command on a verify-slice / verify-pr / verify-gate line, if the line has one.
_orch_verify_line_cmd() {
  local file="$1" key="$2" match cmd
  [ -f "$file" ] || return 1
  match="$(grep -m 1 -Ei "^[[:space:]]*(-[[:space:]]*)?${key}[[:space:]]*:" "$file" || true)"
  [ -n "$match" ] || return 1
  cmd="$(printf '%s\n' "$match" | sed -E "s/^[[:space:]]*(-[[:space:]]*)?${key}[[:space:]]*:[[:space:]]*//I" | tr -d '`' | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//')"
  [ -n "$cmd" ] || return 1
  printf '%s\n' "$cmd"
}

# `.cda/verify.toml`: slice / pr / gate (or verify-slice / …) = "command".
# One command per line. No inline comments.
_orch_verify_toml_cmd() {
  local file="$1" level="$2" line key val
  [ -f "$file" ] || return 1
  while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in
      ''|[[:space:]]\#*|\#*) continue ;;
    esac
    case "$line" in
      *=*) ;;
      *) continue ;;
    esac
    key="${line%%=*}"
    val="${line#*=}"
    key="$(printf '%s' "$key" | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//' | tr '[:upper:]' '[:lower:]')"
    val="$(printf '%s' "$val" | sed -e 's/^[[:space:]]*//' -e 's/[[:space:]]*$//')"
    case "$key" in
      slice|verify-slice) [ "$level" = slice ] || continue ;;
      pr|verify-pr) [ "$level" = pr ] || continue ;;
      gate|verify-gate) [ "$level" = gate ] || continue ;;
      *) continue ;;
    esac
    case "$val" in
      \"*\") val="${val#\"}"; val="${val%\"}" ;;
      \'*\') val="${val#\'}"; val="${val%\'}" ;;
    esac
    [ -n "$val" ] || continue
    printf '%s\n' "$val"
    return 0
  done <"$file"
  return 1
}

# Explicit level: AGENTS.md line, else `.cda/verify.toml`. Not the legacy verify.
_orch_verify_explicit() {
  local dir="$1" level="$2" cmd key
  case "$level" in
    slice) key=verify-slice ;;
    pr) key=verify-pr ;;
    gate) key=verify-gate ;;
    *) return 1 ;;
  esac
  if [ -f "$dir/AGENTS.md" ] && cmd="$(_orch_verify_line_cmd "$dir/AGENTS.md" "$key")"; then
    printf '%s\n' "$cmd"
    return 0
  fi
  if cmd="$(_orch_verify_toml_cmd "$dir/.cda/verify.toml" "$level")"; then
    printf '%s\n' "$cmd"
    return 0
  fi
  return 1
}

# 0 when level $2 (slice|pr|gate) is declared, not merely inherited from verify:.
orch_verify_level_declared() {
  _orch_verify_explicit "$1" "$2" >/dev/null
}

orch_resolve_verify() {
  local dir="$1" role="${2:-worker}" level cmd legacy stripped
  if [ -n "${ORCH_VERIFY:-}" ]; then
    printf '%s\n' "$ORCH_VERIFY"
    return 0
  fi
  level="$(_orch_verify_role_level "$role")"
  if cmd="$(_orch_verify_explicit "$dir" "$level")"; then
    # pr-fix: a free-form level must not hide an allowlisted legacy command.
    # `heavy` is a marker (#637). Allowlist the stripped command and keep the
    # original line, or the marker never reaches the slot.
    if [ "${ORCH_VERIFY_TRUST:-trusted}" = "untrusted" ] && ! _orch_verify_is_allowed "$cmd"; then
      if declare -F orch_heavy_strip >/dev/null 2>&1; then
        stripped="$(orch_heavy_strip "$cmd")"
        if [ -n "$stripped" ] && [ "$stripped" != "$cmd" ] && _orch_verify_is_allowed "$stripped"; then
          printf '%s\n' "$cmd"
          return 0
        fi
      fi
      legacy=""
      if [ -f "$dir/AGENTS.md" ]; then
        legacy="$(_orch_extract_agents_verify "$dir/AGENTS.md" 2>/dev/null || true)"
      fi
      if [ -n "$legacy" ] && [ "$legacy" != "$cmd" ] && _orch_verify_is_allowed "$legacy"; then
        printf '%s\n' "$legacy"
        return 0
      fi
    fi
    printf '%s\n' "$cmd"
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
    "nix develop -c bash scripts/verify.sh"|"bash scripts/verify.sh"|"bash scripts/check.sh") return 0 ;;
    *) return 1 ;;
  esac
}

# $2 is the role: worker (default, verify-slice), pr, or gate.
# The default is worker so a forgotten argument never runs the merge gate.
orch_run_verify() {
  local dir="$1" role="${2:-worker}"
  local cmd exec_cmd heavy=0
  cmd="$(orch_resolve_verify "$dir" "$role")" || return 1
  exec_cmd="$cmd"
  # Strip the marker before the allowlist so `heavy bash scripts/verify.sh` stays allowed.
  if declare -F orch_step_is_heavy >/dev/null 2>&1 && orch_step_is_heavy "$role" "$cmd"; then
    heavy=1
    exec_cmd="$(orch_heavy_strip "$cmd")"
    # A bare marker must not become `eval ""` and pass (ADR-006).
    if [ -z "$exec_cmd" ]; then
      printf 'orch_run_verify: heavy marker left no command\n' >&2
      return 1
    fi
  fi
  if [ "${ORCH_VERIFY_TRUST:-trusted}" = "untrusted" ]; then
    if ! _orch_verify_is_allowed "$exec_cmd"; then
      printf 'orch_run_verify: refusing non-allowlisted verify (untrusted): %s\n' "$exec_cmd" >&2
      printf 'orch_run_verify: set ORCH_VERIFY to an allowlisted command if needed\n' >&2
      return 1
    fi
  fi
  # A multi-line Verify block must fail on its first failing command.
  # The slot, when this step is heavy, is taken around that command (#637).
  if declare -F orch_heavy_exec >/dev/null 2>&1; then
    orch_heavy_exec "$dir" "$heavy" "$exec_cmd"
    return
  fi
  (cd "$dir" && exec "$BASH" -euo pipefail -c "$exec_cmd")
}

# --dry-run: one line per role. A missing command is `(none)`.
orch_print_verify() {
  local dir="$1" role cmd
  for role in worker pr gate; do
    if cmd="$(orch_resolve_verify "$dir" "$role" 2>/dev/null)"; then
      cmd="${cmd//$'\n'/; }"
      printf 'verify[%s]: %s\n' "$role" "$cmd"
    else
      printf 'verify[%s]: (none)\n' "$role"
    fi
  done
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
