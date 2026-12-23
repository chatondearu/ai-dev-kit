#!/usr/bin/env bash
# shellcheck shell=bash

# Agent CLI for role $1 (worker|reviewer|verifier|integrator|pr-fix), printed as
# "<cli>\t<source>". Order: ORCH_AGENT_<ROLE> (role-override) > ORCH_AGENT (override)
# > CLI of the session that launched orch (parent) > first CLI on PATH (path). ADR-010.
orch_resolve_agent() {
  local role="${1:-worker}" var c
  var="ORCH_AGENT_${role^^}"
  var="${var//-/_}"
  if [ -n "${!var:-}" ]; then
    printf '%s\t%s\n' "${!var}" role-override
  elif [ -n "${ORCH_AGENT:-}" ]; then
    printf '%s\t%s\n' "$ORCH_AGENT" override
  elif c="$(orch_parent_agent)" && command -v "$c" >/dev/null 2>&1; then
    printf '%s\t%s\n' "$c" parent
  else
    # claude first: the only CLI with an ADR-019 boundary (orch_agent_boundary).
    for c in claude agent cursor-agent grok opencode agy; do
      if command -v "$c" >/dev/null 2>&1; then
        printf '%s\t%s\n' "$c" path
        return 0
      fi
    done
    printf 'No agent CLI found (tried claude, agent, cursor-agent, grok, opencode, agy). Set ORCH_AGENT.\n' >&2
    return 1
  fi
}

# Agent CLI of the session running us: env markers first, else the nearest ancestor
# process named like a known CLI. ORCH_PS overrides `ps` (tests feed a fake chain).
orch_parent_agent() {
  if [ "${CLAUDECODE:-}" = 1 ]; then echo claude; return 0; fi
  if [ -n "${CODEX_THREAD_ID:-}${CODEX_SESSION_ID:-}" ]; then echo codex; return 0; fi
  # Set by the cursor-agent launcher script (its process comm is `node`).
  case "${CURSOR_INVOKED_AS:-}" in agent|cursor-agent|grok) echo "$CURSOR_INVOKED_AS"; return 0 ;; esac
  local pid="$PPID" ppid comm a1 a2 t n=0
  while [ "${pid:-0}" -gt 1 ] && [ "$n" -lt 64 ]; do
    read -r ppid comm < <(${ORCH_PS:-ps} -o ppid=,comm= -p "$pid" 2>/dev/null) || return 1
    a1="" a2=""
    read -r a1 a2 _ < <(${ORCH_PS:-ps} -o args= -p "$pid" 2>/dev/null) || true
    # comm, then the interpreter and script of args (e.g. `bash /x/bin/agent`).
    for t in "$comm" "$a1" "$a2"; do
      case "${t##*/}" in
        claude|agent|cursor-agent|grok|opencode|codex|agy) echo "${t##*/}"; return 0 ;;
      esac
    done
    pid="$ppid"
    n=$((n + 1))
  done
  return 1
}

# Kit tier table; exported so sandboxed / tmux-replayed shells still find it.
_ORCH_KIT_TIERS="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)/config/tiers.tsv"
export _ORCH_KIT_TIERS

# Tier of role $1 (mirrors resolve_tier in cdamux-core/src/tiers.rs, ADR-024):
#   reviewer: ORCH_TIER_REVIEWER, never below large; ORCH_TIER is ignored.
#   verifier: ORCH_TIER_VERIFIER, never below the worker's tier.
#   others: ORCH_TIER (set by the parent) > ORCH_TIER_<ROLE> > default
#   (integrator small, planner and research large, else medium).
orch_tier_for_role() {
  local role="${1:-worker}" var tier floor t f
  var="ORCH_TIER_${role^^}"
  var="${var//-/_}"
  case "$role" in
    reviewer) floor=large ;;
    verifier) floor="$(orch_tier_for_role worker)" ;;
    *)
      case "$role" in
        integrator) tier=small ;;
        planner | research) tier=large ;;
        *) tier=medium ;;
      esac
      printf '%s\n' "${ORCH_TIER:-${!var:-$tier}}"
      return
      ;;
  esac
  tier="${!var:-$floor}"
  if t="$(orch_tier_rank "$tier")" && f="$(orch_tier_rank "$floor")" && [ "$t" -lt "$f" ]; then
    tier="$floor"
  fi
  printf '%s\n' "$tier"
}

# Position of tier $1 in small < medium < large < xxl; fails for any other value.
orch_tier_rank() {
  case "$1" in
    small) echo 0 ;;
    medium) echo 1 ;;
    large) echo 2 ;;
    xxl) echo 3 ;;
    *) return 1 ;;
  esac
}

# Raise role $1 one tier by exporting ORCH_TIER, bounded by ORCH_TIER_MAX
# (default large). Returns 0 raised, 1 already at the ceiling, 2 tiers do not
# apply. The worker loop does not call this (ADR-024): a parent script may.
# Call it in the shell that runs the next spawn, never in a `$(...)`.
orch_tier_escalate() {
  local role="$1" r t cur rank max_rank tiers=(small medium large xxl)
  r="$(orch_resolve_agent "$role")" || return 2
  t="$(orch_agent_tier "${r%%$'\t'*}" "$role")" || return 2
  [ -n "${t#*$'\t'}" ] || return 2
  cur="${t%%$'\t'*}"
  rank="$(orch_tier_rank "$cur")" || return 2
  max_rank="$(orch_tier_rank "${ORCH_TIER_MAX:-large}")" || max_rank=2
  [ "$rank" -lt "$max_rank" ] || return 1
  export ORCH_TIER="${tiers[rank + 1]}"
}

# Flags of cli $1 at tier $2 from ORCH_TIERS_FILE (else the kit table). agent,
# cursor-agent and grok share the `cursor` rows. Returns 1 when the table is missing,
# 3 when it has no row for the pair.
orch_tier_flags() {
  local cli="$1" tier="$2" f="${ORCH_TIERS_FILE:-$_ORCH_KIT_TIERS}"
  case "$cli" in agent|cursor-agent|grok) cli=cursor ;; agy) cli=antigravity ;; esac
  if [ ! -r "$f" ]; then
    printf 'orch: tiers file not readable: %s\n' "$f" >&2
    return 1
  fi
  awk -F'\t' -v c="$cli" -v t="$tier" \
    '$1 !~ /^#/ && $1 == c && $2 == t { print $3; found = 1; exit } END { exit found ? 0 : 3 }' "$f"
}

# Tier and flags for agent command $1 run as role $2, printed as "<tier>\t<flags>".
# A command that already picks a model (--model / -m) is `pinned`: no tier flags.
# A CLI with no row gets no flags and one warning per run.
orch_agent_tier() {
  local cmd="$1" role="$2" tier flags w rc=0 cli marker
  for w in $cmd; do
    case "$w" in --model|--model=*|-m) printf 'pinned\t\n'; return 0 ;; esac
  done
  tier="$(orch_tier_for_role "$role")"
  cli="$(command -p basename "${cmd%% *}")"
  flags="$(orch_tier_flags "$cli" "$tier")" || rc=$?
  [ "$rc" = 1 ] && return 1
  if [ "$rc" = 3 ]; then
    # Outside an orch run (no ORCH_RUN_ID) every call warns.
    marker="${ORCH_REPO:-.}/.orch/run/.tier-warned-${ORCH_RUN_ID:-}-${cli//[^A-Za-z0-9_-]/_}"
    if [ -z "${ORCH_RUN_ID:-}" ] || [ ! -e "$marker" ]; then
      [ -z "${ORCH_RUN_ID:-}" ] || { mkdir -p "${marker%/*}" && : >"$marker"; } 2>/dev/null || true
      printf 'orch: warn: no tier row for %s/%s; running it without model flags\n' "$cli" "$tier" >&2
    fi
  fi
  printf '%s\t%s\n' "$tier" "$flags"
}

# Model and effort named by agent words $1, printed as "<model>\t<effort>".
orch_model_effort() {
  local m="" e="" prev="" w
  for w in $1; do
    case "$prev" in
      --model|-m) m="$w" ;;
      --effort|--variant|--reasoning-effort) e="$w" ;;
      -c) case "$w" in model_reasoning_effort=*) e="${w#*=}" ;; esac ;;
    esac
    case "$w" in --model=*) m="${w#*=}" ;; esac
    prev="$w"
  done
  # opencode: `provider/model#variant`.
  case "$m" in *'#'*) e="${m##*#}"; m="${m%#*}" ;; esac
  printf '%s\t%s\n' "$m" "$e"
}

# Seconds grok waits for its own background tasks (#628). Grok exits 1 at 600s
# while a long verify is still running. Non-numeric values fall back to 3600.
# Heavy-lock queue time is not part of this number: orch waits after this CLI
# returns (phase=verify-wait, #637).
orch_grok_bg_wait() {
  local n="${ORCH_GROK_BG_WAIT:-3600}"
  case "$n" in
    ''|*[!0-9]*) n=3600 ;;
  esac
  printf '%s\n' "$n"
}

# --dry-run: per role, `agent[<role>]: <cli> (<source>)` then `tier[<role>]: <tier> <flags>`.
# grok flags include `--background-wait-timeout` (ORCH_GROK_BG_WAIT, default 3600).
orch_print_agents() {
  local role r t cli flags
  for role in worker reviewer verifier integrator pr-fix; do
    r="$(orch_resolve_agent "$role" 2>/dev/null)" || r="none"$'\t'"unresolved"
    cli="${r%%$'\t'*}"
    printf 'agent[%s]: %s (%s)\n' "$role" "$cli" "${r#*$'\t'}"
    t="$(orch_agent_tier "$cli" "$role")" || t="error"$'\t'
    flags="${t#*$'\t'}"
    case "$(command -p basename "${cli%% *}")" in
      grok) flags="${flags:+$flags }--background-wait-timeout $(orch_grok_bg_wait)" ;;
    esac
    printf 'tier[%s]: %s %s\n' "$role" "${t%%$'\t'*}" "$flags"
  done
}

# Product client name (ADR-011 §1) — defined in cdamux_state.sh; source if missing
# (agents.sh alone, e.g. headless / unit tests).
if ! declare -F orch_cdamux_agent_name >/dev/null; then
  _ORCH_CDAMUX_STATE_LIB="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/cdamux_state.sh"
  # shellcheck source=cdamux_state.sh
  # shellcheck disable=SC1091
  [ -f "$_ORCH_CDAMUX_STATE_LIB" ] && source "$_ORCH_CDAMUX_STATE_LIB"
  unset _ORCH_CDAMUX_STATE_LIB
fi

# Kept for headless.sh: prints the kind (custom|cursor|claude|opencode|codex) and
# exports ORCH_AGENT_BIN.
orch_detect_agent() {
  local r
  r="$(orch_resolve_agent worker)" || return 1
  export ORCH_AGENT_BIN="${r%%$'\t'*}"
  if [ -n "${ORCH_AGENT:-}" ]; then
    printf 'custom\n'
    return 0
  fi
  case "$ORCH_AGENT_BIN" in
    agent|cursor-agent|grok) printf 'cursor\n';;
    agy) printf 'antigravity\n';;
    *) printf '%s\n' "$ORCH_AGENT_BIN";;
  esac
}

# Absolute path of command $1 with its directory's symlinks resolved; fails when not found.
_orch_exe_path() {
  local p
  p="$(command -v "$1" 2>/dev/null)" || return 1
  case "$p" in /*) ;; *) return 1 ;; esac
  printf '%s/%s\n' "$(cd "$(dirname "$p")" && pwd -P)" "$(basename "$p")"
}

# ADR-019 amendment 2026-12-07, fail closed: only claude runs with a rendered boundary
# (allowlist + push guard). Agent command $1 counts as claude only when its executable is
# the `claude` found on PATH (a bare `claude`, or a path to that same file); any other CLI
# (cursor, opencode, codex, agy, a custom command or another `claude` binary) runs only
# with ORCH_UNGUARDED=1, said loudly on stderr (the worker log).
orch_agent_boundary() {
  local exe="${1%% *}" name want got
  name="$(command -p basename "$exe")"
  if [ "$name" = claude ]; then
    want="$(_orch_exe_path claude)" && got="$(_orch_exe_path "$exe")" && [ "$want" = "$got" ] && return 0
    name="$exe (not the claude on PATH)"
  fi
  if [ "${ORCH_UNGUARDED:-0}" != 1 ]; then
    printf 'orch: no ADR-019 worker boundary for %s (card worker-boundary-non-claude); use ORCH_AGENT=claude, or set ORCH_UNGUARDED=1 to run it without one\n' "$name" >&2
    return 1
  fi
  printf 'orch: WARNING %s runs WITHOUT the ADR-019 boundary (ORCH_UNGUARDED=1)\n' "$name" >&2
}

# Run the agent CLI of role ORCH_ROLE (default worker) on prompt file $2 in worktree $1.
orch_agent_run() {
  local wt="$1" prompt_file="$2" r t role="${ORCH_ROLE:-worker}" me aid
  unset ORCH_AGENT_CLI ORCH_AGENT_MODEL ORCH_AGENT_EFFORT ORCH_AGENT_TIER
  r="$(orch_resolve_agent "$role")" || return 1
  export ORCH_AGENT_BIN="${r%%$'\t'*}"
  t="$(orch_agent_tier "$ORCH_AGENT_BIN" "$role")" || return 1
  # Exported: the tmux runner replays the environment, not our functions.
  export ORCH_TIER_FLAGS="${t#*$'\t'}"
  # What this call runs, for CDAMUX agents (worker / pr-fix) and graph nodes.
  me="$(orch_model_effort "$ORCH_AGENT_BIN $ORCH_TIER_FLAGS")"
  ORCH_AGENT_CLI="$(command -p basename "${ORCH_AGENT_BIN%% *}")"
  export ORCH_AGENT_CLI ORCH_AGENT_MODEL="${me%%$'\t'*}" ORCH_AGENT_EFFORT="${me#*$'\t'}" \
    ORCH_AGENT_TIER="${t%%$'\t'*}"
  orch_agent_boundary "$ORCH_AGENT_BIN" || return 1
  case "$role" in
    worker|pr-fix)
      if [ -n "${ORCH_WORKER_ID:-}" ] && declare -F orch_progress_agent >/dev/null; then
        orch_progress_agent "$ORCH_WORKER_ID"
      fi
      ;;
  esac
  # Exported for the tmux runner. Claude never runs without the rendered allowlist: its
  # user-scope allows would otherwise be the only rules (ADR-019).
  ORCH_AGENT_SETTINGS="$(orch_agent_settings "$wt" "$role")" || ORCH_AGENT_SETTINGS=""
  export ORCH_AGENT_SETTINGS
  if [ -z "$ORCH_AGENT_SETTINGS" ] && [ "$ORCH_AGENT_CLI" = claude ]; then
    printf 'orch: cannot render worker permission settings (ORCH_REPO, jq, cda-hook or %s missing); not running claude\n' \
      "$ORCH_SETTINGS_TEMPLATE" >&2
    return 1
  fi
  # Before any agent starts: a trust prompt would leave a dead pane (#531).
  orch_trust_preflight "${ORCH_REPO:-}" "$wt" "$ORCH_AGENT_CLI" || return 1
  aid=""
  if [ -n "${ORCH_WORKER_ID:-}" ] && declare -F orch_cdamux_worker_agent_id >/dev/null; then
    aid="$(orch_cdamux_worker_agent_id "$ORCH_WORKER_ID")"
  fi
  if [ -n "${ORCH_WORKER_ID:-}" ] && orch_tmux_on; then
    orch_tmux_agent_run "$wt" "$prompt_file" "$aid"
    return
  fi
  _orch_agent_exec_as "$wt" "$prompt_file" "$aid"
}

# Trust preflight (ADR-013 rule 6, #531), same rules as cdamux `trust::check`: before agent
# CLI $3 starts in worktree $2 of repo $1, mise and direnv must already trust it; claude
# folder trust is copied from the repo by `cdamux worker trust`. Writes nothing itself.
# $2 not a linked git worktree: nothing to check. A refusal is one line on stderr.
orch_trust_preflight() {
  local src="$1" wt="$2" cli="$3" gd common prefixes slashed cfg d out=""
  gd="$(git -C "$wt" rev-parse --path-format=absolute --git-dir 2>/dev/null)" || return 0
  common="$(git -C "$wt" rev-parse --path-format=absolute --git-common-dir 2>/dev/null)" || return 0
  [ "$gd" != "$common" ] || return 0
  src="$(cd "${src:-${common%/.git}}" && pwd -P)" && wt="$(cd "$wt" && pwd -P)" || return 1
  [ "$wt" != "$src" ] || return 0
  # direnv matches a prefix as a string, so its entries end with `/`.
  prefixes="\"$src\"" slashed="\"$src/\""
  case "$wt" in
    "$src"/*) ;;
    *) prefixes="$prefixes, \"${wt%/*}\"" slashed="$slashed, \"${wt%/*}/\"" ;;
  esac
  # The source must pass too: a prefix list may trust a whole worktrees dir, and a
  # worktree inherits trust, it does not get its own.
  if [ -f "$src/mise.toml" ] && [ -f "$wt/mise.toml" ] && command -v mise >/dev/null 2>&1; then
    for d in "$src" "$wt"; do
      # Fail closed: some config reported trusted and none untrusted.
      if ! out="$(cd "$d" && mise trust --show 2>/dev/null)" ||
        ! grep -q ': trusted[[:space:]]*$' <<<"$out" || grep -q ': untrusted[[:space:]]*$' <<<"$out"; then
        printf 'trust: %s/mise.toml is not trusted by mise: add %s to trusted_config_paths under [settings] in ~/.config/mise/conf.d/cda-trusted.toml (or enable cda.aitools.trust)\n' \
          "$d" "$prefixes" >&2
        return 1
      fi
    done
  fi
  if [ -f "$src/.envrc" ] && [ -f "$wt/.envrc" ] && command -v direnv >/dev/null 2>&1; then
    for d in "$src" "$wt"; do
      if ! out="$(cd "$d" && direnv status 2>/dev/null)" ||
        ! grep -qE '^[[:space:]]*Found RC allowed (0|true)[[:space:]]*$' <<<"$out"; then
        # direnv reads $DIRENV_CONFIG/direnv.toml (NixOS: /etc/direnv), not ~/.config, when set.
        printf 'trust: %s/.envrc is not allowed by direnv: add %s to prefix under [whitelist] in %s/direnv.toml (or enable cda.aitools.trust)\n' \
          "$d" "$slashed" "${DIRENV_CONFIG:-${XDG_CONFIG_HOME:-$HOME/.config}/direnv}" >&2
        return 1
      fi
    done
  fi
  [ "$cli" = claude ] || return 0
  cfg="${CLAUDE_CONFIG_DIR:-$HOME}/.claude.json"
  _orch_claude_trusted "$cfg" "$wt" && return 0
  # $src may itself be a worktree: the main checkout's trust counts too.
  if ! _orch_claude_trusted "$cfg" "$src" && ! _orch_claude_trusted "$cfg" "${common%/.git}"; then
    printf 'trust: %s is not a trusted Claude folder: set projects."%s".hasTrustDialogAccepted = true in %s (or run claude there once and accept)\n' \
      "$src" "$src" "$cfg" >&2
    return 1
  fi
  # Only cdamux writes the Claude config.
  out=""
  if command -v cdamux >/dev/null 2>&1; then
    out="$(cdamux worker trust --repo "$src" "$wt" 2>&1)" && return 0
  fi
  case "$out" in
    trust:*) printf '%s\n' "$out" >&2 ;;
    *) printf 'trust: %s is not a trusted Claude folder and no cdamux can copy the trust of %s: set projects."%s".hasTrustDialogAccepted = true in %s\n' \
      "$wt" "$src" "$wt" "$cfg" >&2 ;;
  esac
  return 1
}

# True when Claude config $1 marks folder $2 as trusted.
_orch_claude_trusted() {
  [ -f "$1" ] && jq -e --arg p "$2" '.projects[$p].hasTrustDialogAccepted == true' "$1" >/dev/null 2>&1
}

# Exported like _ORCH_KIT_TIERS: agents run in `bash -c` / sandboxed / tmux-replayed shells.
ORCH_SETTINGS_TEMPLATE="${ORCH_SETTINGS_TEMPLATE:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../../templates" && pwd)/worker-settings.json}"
export ORCH_SETTINGS_TEMPLATE

# orch_default_branch (Q4) lives in worktree.sh; headless.sh and tests source agents.sh alone.
declare -F orch_default_branch >/dev/null || source "$(dirname "${BASH_SOURCE[0]}")/worktree.sh"

# The worker guard binary (PRD-533) as an absolute path: CDA_HOOK, else `cda-hook` on PATH.
# Fails with one line when absent: no guard, no claude worker (ADR-019, fail closed).
orch_cda_hook() {
  local h="${CDA_HOOK:-}"
  [ -n "$h" ] || h="$(command -v cda-hook 2>/dev/null || true)"
  case "$h" in
    /*) [ -f "$h" ] && [ -x "$h" ] && { printf '%s\n' "$h"; return 0; } ;;
  esac
  printf 'orch: cda-hook not found (set CDA_HOOK or put it on PATH: nix build .#cda-hook)\n' >&2
  return 1
}

# `rm *` and the by-path foam-board.sh rules are safe only if the guard narrows them, and
# cda-hook may be older than the template (kit updated, binary not rebuilt): true when
# cda-hook $1 refuses `rm -rf x` (same probe as cdamux `fit_to_guard`).
orch_guard_narrows_rm() {
  local rc=0
  "$1" push-guard '' '' '' '' <<<'{"tool_name":"Bash","tool_input":{"command":"rm -rf x"}}' \
    >/dev/null 2>&1 || rc=$?
  [ "$rc" = 2 ]
}

# Render the worker permission template (ADR-019) for worktree $1 (role $2) with the
# `cda-hook push-guard` hook: push only to its own branch (ORCH_PUSH_BRANCH, e.g. a pr-fix
# head ref, else the checked-out branch), never to the default one. Prints the settings file
# path; fails without ORCH_REPO (the file never goes inside the worktree), jq, cda-hook or
# the template.
orch_agent_settings() {
  local wt="$1" out dir branch="" default="" tdir kit="" hook cdamux_home=""
  [ -n "${ORCH_REPO:-}" ] || return 1
  command -v jq >/dev/null 2>&1 && [ -f "$ORCH_SETTINGS_TEMPLATE" ] || return 1
  hook="$(orch_cda_hook)" || return 1
  dir="$ORCH_REPO/.orch/run"
  out="$dir/settings-$(command -p basename "$wt").json"
  mkdir -p "$dir" || return 1
  if git -C "$wt" rev-parse --git-dir >/dev/null 2>&1; then
    branch="${ORCH_PUSH_BRANCH:-$(git -C "$wt" branch --show-current 2>/dev/null || true)}"
    default="$(orch_default_branch "$wt")" || default=""
  fi
  # Kit root (templates live in <kit>/skills/core/cda-dev/templates): the guard lets its
  # scripts run. Physical path first: an installed skill is a link into the kit, and
  # `cd ..` on the logical path ends up in the home directory.
  tdir="$(cd "$(dirname "$ORCH_SETTINGS_TEMPLATE")" && pwd -P)" || return 1
  [ -f "$tdir/../../cda-kanban/scripts/foam-board.sh" ] && kit="$(cd "$tdir/../../../.." && pwd -P)"
  ! declare -F orch_cdamux_home >/dev/null || cdamux_home="$(orch_cdamux_home)"
  # Absolute cda-hook: the hook fails closed (`|| exit 2`), and a worker PATH may lack it.
  local claude="${CLAUDE_CONFIG_DIR:-${HOME:+$HOME/.claude}}"
  orch_render_settings "$branch" "$default" "$(cd "$wt" && pwd -P)" "$kit" "$hook" \
    "${claude:+$claude/skills}" "$cdamux_home" "$out" \
    <"$ORCH_SETTINGS_TEMPLATE" >"$out" || return 1
  if ! orch_guard_narrows_rm "$hook"; then
    printf 'orch: WARNING %s does not refuse rm -rf (older than the kit?): worker gets no rm or foam-board.sh path rules (rebuild: nix build .#cda-hook)\n' "$hook" >&2
    jq '.permissions.allow |= map(select(. != "Bash(rm *)" and (contains("/foam-board.sh ") | not)))' \
      "$out" >"$out.tmp" && mv "$out.tmp" "$out" || return 1
  fi
  # The reviewer writes its verdict in a mktemp dir outside the worktree (orch.sh review
  # gate): allow that one file by glob, so the settings never name the random dir.
  if [ "${2:-}" = reviewer ]; then
    local t="${TMPDIR:-/tmp}" tp
    t="${t%/}"; tp="$(cd "$t" && pwd -P)" || return 1
    jq --arg a "Edit(/$t/orch-review.*/verdict)" --arg b "Edit(/$tp/orch-review.*/verdict)" \
      '.permissions.allow += ([$a, $b] | unique)' "$out" >"$out.tmp" && mv "$out.tmp" "$out" || return 1
  fi
  printf '%s\n' "$out"
}

# Template on stdin → settings on stdout for branch $1, default branch $2, worktree $3,
# kit root $4, the cda-hook binary $5, the Claude config skills dir $6 and $CDAMUX_HOME $7
# (same rule as cdamux `worker_settings_json_with`). A branch or default branch outside
# [A-Za-z0-9._/@+-] counts as unknown; no push is allowed when either is unknown or they
# are equal. The guard gets the worktree and kit root (empty: no kit script runs) and the
# cdamux home (empty: no argument). Rules naming an unknown kit or skills dir are dropped.
# A path with a quote, paren or `*` is refused.
orch_render_settings() {
  local b="$1" d="$2" k="${4:-}" h="${5:-}" s="${6:-}" c="${7:-}" f="${8:-}" ref='^[A-Za-z0-9._/@+-]+$'
  case "$3$k$h$s$c$f" in *[\'\"\(\)\*]*) return 1;; esac
  [ -n "$3" ] && [ -n "$h" ] || return 1
  [[ "$b" =~ $ref ]] || b=""
  [[ "$d" =~ $ref ]] || d=""
  { [ -n "$d" ] && [ "$b" != "$d" ]; } || b=""
  jq --arg b "$b" --arg d "$d" --arg w "$3" --arg k "$k" --arg h "$h" --arg s "$s" --arg c "$c" --arg f "$f" '
    def drop($p): .permissions |= map_values(map(select(contains($p) | not)));
    (if $d == "" then drop("__DEFAULT__") else . end)
    | (if $k == "" then drop("__KIT__") else . end)
    | (if $s == "" then drop("__SKILLS__") else . end)
    | (if $b == "" then .permissions.allow |= map(select(startswith("Bash(git push") | not)) else . end)
    | (if $c == "" then walk(if type == "string" then sub(" '"'"'--cdamux-home=__CDAMUX_HOME__'"'"'"; "") else . end) else . end)
    | (if $f == "" then walk(if type == "string" then sub(" '"'"'--settings=__SETTINGS__'"'"'"; "") else . end) else . end)
    | walk(if type == "string"
           then gsub("__SETTINGS__"; $f) | gsub("__BRANCH__"; $b) | gsub("__DEFAULT__"; $d) | gsub("__WORKTREE__"; $w)
             | gsub("__KIT__"; $k) | gsub("__SKILLS__"; $s) | gsub("__CDAMUX_HOME__"; $c)
             | gsub("__CDA_HOOK__"; $h)
           else . end)'
}

# _orch_agent_exec as agent id $3 (unset when empty), never as orch: the agent's
# cdamux hooks and `cdamux msg` default to CDAMUX_AGENT_ID, which is orch's own id.
# CARGO_INCREMENTAL=0 unless set: incremental builds write thousands of files the EDR scans.
_orch_agent_exec_as() {
  (
    export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}"
    if [ -n "${3:-}" ]; then export CDAMUX_AGENT_ID="$3"; else unset CDAMUX_AGENT_ID; fi
    _orch_agent_exec "$1" "$2"
  )
}

# Run $ORCH_AGENT_BIN on a prompt file in worktree $1 (stdout/stderr inherited).
_orch_agent_exec() {
  local wt="$1" prompt_file="$2"
  local bin=( $ORCH_AGENT_BIN ) tf=( ${ORCH_TIER_FLAGS:-} )
  local name
  name=$(command -p basename "${bin[0]}")
  case "$name" in
    claude)
      # ADR-019: dontAsk = only the rendered allowlist runs, anything else is denied
      # (never a bypass flag); the push guard hook parses git push argv.
      (cd "$wt" && "${bin[@]}" -p --permission-mode dontAsk --settings "${ORCH_AGENT_SETTINGS:?}" ${tf[@]+"${tf[@]}"} <"$prompt_file")
      ;;
    opencode)
      (cd "$wt" && "${bin[@]}" run ${tf[@]+"${tf[@]}"} <"$prompt_file")
      ;;
    codex)
      # `exec -` reads the prompt from stdin; writes confined to the worktree (ADR-019 gap:
      # no per-command allowlist, the git dir of a linked worktree is outside the sandbox).
      (cd "$wt" && "${bin[@]}" exec --sandbox workspace-write ${tf[@]+"${tf[@]}"} - <"$prompt_file")
      ;;
    agent|cursor-agent)
      # --print --trust: skip the workspace-trust prompt; never a bypass flag (ADR-019).
      # Unapproved shell commands are still rejected; the allowlist lives in
      # ~/.cursor/cli-config.json (no per-branch rules).
      (cd "$wt" && "${bin[@]}" -p --trust ${tf[@]+"${tf[@]}"} "$(cat "$prompt_file")")
      ;;
    grok)
      # Same as cursor, plus a wait that outlasts a background verify (#628).
      # Grok's own default is 600s; it then exits 1 and the run is lost.
      (cd "$wt" && "${bin[@]}" -p --trust --background-wait-timeout "$(orch_grok_bg_wait)" ${tf[@]+"${tf[@]}"} "$(cat "$prompt_file")")
      ;;
    agy)
      # Headless print mode (docs: unauthenticated CI exits; it does not hang).
      # `agy -p` takes the prompt next; tier flags (`--effort`) follow it.
      (cd "$wt" && "${bin[@]}" -p "$(cat "$prompt_file")" ${tf[@]+"${tf[@]}"})
      ;;
    *)
      (cd "$wt" && "${bin[@]}" <"$prompt_file")
      ;;
  esac
}

# ORCH_TMUX defaults on (ADR-011 §1); headless for tests and --sandbox (tmux is outside bwrap).
orch_tmux_on() {
  [ "${ORCH_TMUX:-1}" = 1 ] && [ "${ORCH_SANDBOX:-0}" != 1 ] && command -v tmux >/dev/null 2>&1
}

# Session name for worker $1: orch-<run>-<worker>, tmux-safe. Empty $1 → the run prefix.
orch_tmux_session() {
  printf '%s\n' "$(printf 'orch-%s-%s' "${ORCH_RUN_ID:-run}" "$1" | tr -c 'A-Za-z0-9_-' '_')"
}

# Agent output log of worker $1 (Fleet reads path from the CDAMUX agent / per-worker json).
orch_tmux_log() {
  printf '%s/.orch/run/%s.log\n' "${ORCH_REPO:-.}" "$1"
}

# Run the agent in the worker's session, wait for its exit code, append its output to
# the worker log and echo it back on stdout (callers parse it, e.g. the review verdict).
# The session is killed after the agent exits unless ORCH_TMUX_KEEP=1.
# $3: agent id the agent runs as (see _orch_agent_exec_as).
orch_tmux_agent_run() {
  local wt="$1" prompt_file="$2" aid="${3:-}"
  local s log rcf runner off rc parent="" bin=( $ORCH_AGENT_BIN )
  s="$(orch_tmux_session "$ORCH_WORKER_ID")"
  log="$(orch_tmux_log "$ORCH_WORKER_ID")"
  mkdir -p "$(dirname "$log")"
  touch "$log"
  if ! tmux has-session -t "=$s:" 2>/dev/null; then
    # Placeholder command so remain-on-exit is set before the agent can exit.
    if ! tmux new-session -d -s "$s" -c "$wt" cat 2>/dev/null; then
      printf 'orch: tmux new-session %s failed; running the agent inline\n' "$s" >&2
      _orch_agent_exec_as "$wt" "$prompt_file" "$aid"
      return
    fi
    tmux set-option -w -t "=$s:" remain-on-exit on >/dev/null
    orch_tmux_neutralize_detach
  fi
  if [ -n "${TMUX:-}" ]; then
    parent="$(tmux display-message -p '#{session_name}' 2>/dev/null || true)"
  fi
  tmux set-option -t "=$s:" @cdamux_run "${ORCH_RUN_ID:-run}" \; \
    set-option -t "=$s:" @cdamux_role worker \; \
    set-option -t "=$s:" @cdamux_agent "$(orch_cdamux_agent_name "${bin[0]}")" \; \
    set-option -t "=$s:" @cdamux_state running >/dev/null
  [ -z "$parent" ] || tmux set-option -t "=$s:" @cdamux_parent "$parent" >/dev/null

  # The tmux server does not inherit our environment: the runner replays it. It holds
  # secrets (mktemp → 0600) and deletes itself before doing anything else.
  rcf="$(mktemp "${TMPDIR:-/tmp}/orch-agent-rc.XXXXXX")"
  runner="$(mktemp "${TMPDIR:-/tmp}/orch-agent.XXXXXX")"
  {
    printf 'rm -f -- "$0"\n_t=${TMUX-} _tp=${TMUX_PANE-}\n{\n'
    export -p
    printf '} 2>/dev/null\nexport TMUX="$_t" TMUX_PANE="$_tp"\n'
    # orch_grok_bg_wait: the tmux runner does not source agents.sh (#628).
    declare -f _orch_agent_exec _orch_agent_exec_as orch_grok_bg_wait
    printf '_orch_agent_exec_as %q %q %q 2>&1 | tee -a %q\n' "$wt" "$prompt_file" "$aid" "$log"
    printf 'echo "${PIPESTATUS[0]}" >%q\n' "$rcf"
  } >"$runner"
  off="$(wc -c <"$log" | tr -d ' ')"
  tmux respawn-pane -k -t "=$s:" "$(printf '%q %q' "$BASH" "$runner")"
  # Done when the rc lands, the pane dies (agent killed) or the session is gone.
  while [ ! -s "$rcf" ] && [ "$(tmux display-message -p -t "=$s:" '#{pane_dead}' 2>/dev/null)" = 0 ]; do
    sleep 0.2
  done
  rc="$(cat "$rcf" 2>/dev/null || true)"
  rm -f "$rcf" "$runner"
  [ -n "$rc" ] || rc=1
  tail -c +"$((off + 1))" "$log"
  if [ "${ORCH_TMUX_KEEP:-0}" = 1 ]; then
    tmux set-option -t "=$s:" @cdamux_state "$([ "$rc" = 0 ] && echo done || echo error)" 2>/dev/null || true
  else
    orch_tmux_neutralize_detach
    tmux kill-session -t "=$s:" 2>/dev/null || true
  fi
  return "$rc"
}

# tmux 3.7.x: global detach-on-destroy next|previous makes ANY kill-session
# exit the whole server. Flip it to `on` when a session is created and before
# each kill, so our kills and bare ones from agents stay local.
orch_tmux_neutralize_detach() {
  case "$(tmux show-options -gv detach-on-destroy 2>/dev/null)" in
    next|previous) tmux set-option -g detach-on-destroy on 2>/dev/null || true ;;
  esac
}

# Kill every session of this run (Ctrl-C path: agents must not outlive orch).
orch_tmux_kill_run() {
  orch_tmux_on || return 0
  local p s
  p="$(orch_tmux_session "")"
  orch_tmux_neutralize_detach
  tmux list-sessions -F '#{session_name}' 2>/dev/null | while IFS= read -r s; do
    case "$s" in "$p"*) tmux kill-session -t "=$s:" 2>/dev/null || true ;; esac
  done
}
