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
    for c in claude agent cursor-agent opencode agy; do
      if command -v "$c" >/dev/null 2>&1; then
        printf '%s\t%s\n' "$c" path
        return 0
      fi
    done
    printf 'No agent CLI found (tried claude, agent, cursor-agent, opencode, agy). Set ORCH_AGENT.\n' >&2
    return 1
  fi
}

# Agent CLI of the session running us: env markers first, else the nearest ancestor
# process named like a known CLI. ORCH_PS overrides `ps` (tests feed a fake chain).
orch_parent_agent() {
  if [ "${CLAUDECODE:-}" = 1 ]; then echo claude; return 0; fi
  if [ -n "${CODEX_THREAD_ID:-}${CODEX_SESSION_ID:-}" ]; then echo codex; return 0; fi
  # Set by the cursor-agent launcher script (its process comm is `node`).
  case "${CURSOR_INVOKED_AS:-}" in agent|cursor-agent) echo "$CURSOR_INVOKED_AS"; return 0 ;; esac
  local pid="$PPID" ppid comm a1 a2 t n=0
  while [ "${pid:-0}" -gt 1 ] && [ "$n" -lt 64 ]; do
    read -r ppid comm < <(${ORCH_PS:-ps} -o ppid=,comm= -p "$pid" 2>/dev/null) || return 1
    a1="" a2=""
    read -r a1 a2 _ < <(${ORCH_PS:-ps} -o args= -p "$pid" 2>/dev/null) || true
    # comm, then the interpreter and script of args (e.g. `bash /x/bin/agent`).
    for t in "$comm" "$a1" "$a2"; do
      case "${t##*/}" in
        claude|agent|cursor-agent|opencode|codex|agy) echo "${t##*/}"; return 0 ;;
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

# Tier of role $1: ORCH_TIER (current tier, raised on failure by orch_tier_escalate) >
# ORCH_TIER_<ROLE> > default (reviewer large, integrator small, other roles medium).
# ADR-010; reviewer large per M14 (the gate must not be weaker than the writer).
orch_tier_for_role() {
  local role="${1:-worker}" var
  var="ORCH_TIER_${role^^}"
  var="${var//-/_}"
  if [ -n "${ORCH_TIER:-}" ]; then
    printf '%s\n' "$ORCH_TIER"
  elif [ -n "${!var:-}" ]; then
    printf '%s\n' "${!var}"
  elif [ "$role" = reviewer ]; then
    echo large
  elif [ "$role" = integrator ]; then
    echo small
  else
    echo medium
  fi
}

# Position of tier $1 in small < medium < large; fails for any other value.
orch_tier_rank() {
  case "$1" in small) echo 0 ;; medium) echo 1 ;; large) echo 2 ;; *) return 1 ;; esac
}

# After a failure of role $1: raise it one tier by exporting ORCH_TIER, bounded by
# ORCH_TIER_MAX (default large). Returns 0 raised, 1 already at the ceiling, 2 tiers
# do not apply (pinned command, CLI with no table row, tier outside small|medium|large).
# Call it in the shell that runs the loop, never in a `$(...)`. ADR-010.
orch_tier_escalate() {
  local role="$1" r t cur rank max_rank tiers=(small medium large)
  r="$(orch_resolve_agent "$role")" || return 2
  t="$(orch_agent_tier "${r%%$'\t'*}" "$role")" || return 2
  [ -n "${t#*$'\t'}" ] || return 2
  cur="${t%%$'\t'*}"
  rank="$(orch_tier_rank "$cur")" || return 2
  max_rank="$(orch_tier_rank "${ORCH_TIER_MAX:-large}")" || max_rank=2
  [ "$rank" -lt "$max_rank" ] || return 1
  export ORCH_TIER="${tiers[rank + 1]}"
}

# Flags of cli $1 at tier $2 from ORCH_TIERS_FILE (else the kit table). agent and
# cursor-agent share the `cursor` rows. Returns 1 when the table is missing, 3 when
# it has no row for the pair.
orch_tier_flags() {
  local cli="$1" tier="$2" f="${ORCH_TIERS_FILE:-$_ORCH_KIT_TIERS}"
  case "$cli" in agent|cursor-agent) cli=cursor ;; agy) cli=antigravity ;; esac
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
      --effort|--variant) e="$w" ;;
      -c) case "$w" in model_reasoning_effort=*) e="${w#*=}" ;; esac ;;
    esac
    case "$w" in --model=*) m="${w#*=}" ;; esac
    prev="$w"
  done
  printf '%s\t%s\n' "$m" "$e"
}

# --dry-run: per role, `agent[<role>]: <cli> (<source>)` then `tier[<role>]: <tier> <flags>`.
orch_print_agents() {
  local role r t
  for role in worker reviewer verifier integrator pr-fix; do
    r="$(orch_resolve_agent "$role" 2>/dev/null)" || r="none"$'\t'"unresolved"
    printf 'agent[%s]: %s (%s)\n' "$role" "${r%%$'\t'*}" "${r#*$'\t'}"
    t="$(orch_agent_tier "${r%%$'\t'*}" "$role")" || t="error"$'\t'
    printf 'tier[%s]: %s %s\n' "$role" "${t%%$'\t'*}" "${t#*$'\t'}"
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
    agent|cursor-agent) printf 'cursor\n';;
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

# ADR-019 amendments 2026-12-07 / 2026-12-08, fail closed: only claude and codex run with a
# rendered boundary (claude: allowlist + push guard; codex: own CODEX_HOME, see
# orch_codex_home). Agent command $1 counts as one of them only when its executable is the
# `claude` / `codex` found on PATH (bare, or a path to that same file); any other CLI
# (cursor, opencode, agy, a custom command or another binary of that name) runs only with
# ORCH_UNGUARDED=1, said loudly on stderr (the worker log).
orch_agent_boundary() {
  local exe="${1%% *}" name want got
  name="$(command -p basename "$exe")"
  if [ "$name" = claude ] || [ "$name" = codex ]; then
    want="$(_orch_exe_path "$name")" && got="$(_orch_exe_path "$exe")" && [ "$want" = "$got" ] && return 0
    name="$exe (not the $name on PATH)"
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
    printf 'orch: cannot render worker permission settings (ORCH_REPO, jq, node or %s missing); not running claude\n' \
      "$ORCH_SETTINGS_TEMPLATE" >&2
    return 1
  fi
  # Codex runs on its own CODEX_HOME rendered from those settings (ADR-019 amendment 2026-12-08).
  if [ "$ORCH_AGENT_CLI" = codex ]; then
    local cx=( $ORCH_AGENT_BIN )
    if ! orch_codex_version_ok "$("${cx[0]}" --version 2>/dev/null)"; then
      printf 'orch: codex worker needs codex-cli >= %s (hook onFailure, ADR-019); not running codex\n' \
        "$ORCH_CODEX_MIN_VERSION" >&2
      return 1
    fi
    if [ -z "$ORCH_AGENT_SETTINGS" ] || ! ORCH_AGENT_SETTINGS="$(orch_codex_home "$wt" "$ORCH_AGENT_SETTINGS")"; then
      printf 'orch: cannot render the codex worker home (ADR-019); not running codex\n' >&2
      return 1
    fi
    export ORCH_AGENT_SETTINGS
  fi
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

# Exported like _ORCH_KIT_TIERS: agents run in `bash -c` / sandboxed / tmux-replayed shells.
ORCH_SETTINGS_TEMPLATE="${ORCH_SETTINGS_TEMPLATE:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../../templates" && pwd)/worker-settings.json}"
export ORCH_SETTINGS_TEMPLATE

# orch_default_branch (Q4) lives in worktree.sh; headless.sh and tests source agents.sh alone.
declare -F orch_default_branch >/dev/null || source "$(dirname "${BASH_SOURCE[0]}")/worktree.sh"

# Render the worker permission template (ADR-019) for worktree $1 (role $2) next to the push guard
# hook: push only to its own branch (ORCH_PUSH_BRANCH, e.g. a pr-fix head ref, else the
# checked-out branch), never to the default one. Prints the settings file path; fails
# without ORCH_REPO (the files never go inside the worktree), jq, node or the template.
orch_agent_settings() {
  local wt="$1" out dir branch="" default="" tdir kit="" guard tmp
  [ -n "${ORCH_REPO:-}" ] || return 1
  command -v jq >/dev/null 2>&1 && command -v node >/dev/null 2>&1 && [ -f "$ORCH_SETTINGS_TEMPLATE" ] || return 1
  dir="$ORCH_REPO/.orch/run"
  out="$dir/settings-$(command -p basename "$wt").json"
  tdir="$(dirname "$ORCH_SETTINGS_TEMPLATE")"
  guard="$dir/worker-push-guard.mjs"
  mkdir -p "$dir" || return 1
  # A directory (or a symlink to one) stays. Rename onto a mode-0444 file:
  # unlink needs a writable directory, not a writable file (ADR-020).
  # Plain mv, not mv -T: stock macOS mv has no -T.
  if [ -d "$guard" ]; then
    return 1
  fi
  tmp="$(mktemp "$dir/.worker-push-guard.XXXXXX")" || return 1
  if ! cp -- "$tdir/worker-push-guard.mjs" "$tmp" || ! chmod u+w "$tmp" || ! mv -f -- "$tmp" "$guard"; then
    rm -f -- "$tmp"
    return 1
  fi
  if git -C "$wt" rev-parse --git-dir >/dev/null 2>&1; then
    branch="${ORCH_PUSH_BRANCH:-$(git -C "$wt" branch --show-current 2>/dev/null || true)}"
    default="$(orch_default_branch "$wt")" || default=""
  fi
  # Kit root (templates live in <kit>/skills/core/cda-dev/templates): the guard lets its
  # read-only scripts run.
  [ -f "$tdir/../../cda-kanban/scripts/foam-board.sh" ] && kit="$(cd "$tdir/../../../.." && pwd -P)"
  # Absolute node: the hook fails closed (`|| exit 2`), and a worker PATH may lack node.
  orch_render_settings "$branch" "$default" "$(cd "$wt" && pwd -P)" "$guard" "$kit" \
    "$(command -v node)" <"$ORCH_SETTINGS_TEMPLATE" >"$out" || return 1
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
# push guard $4, kit root $5 and node binary $6 (default `node`; same rule as cdamux
# `worker_settings_json`). A branch or default branch outside [A-Za-z0-9._/@+-] counts as
# unknown; no push is allowed when either is unknown or they are equal. The guard gets the
# worktree and kit root (empty: no kit script runs). A path with a quote, paren or `*` is
# refused.
orch_render_settings() {
  local b="$1" d="$2" k="${5:-}" n="${6:-node}" ref='^[A-Za-z0-9._/@+-]+$'
  case "$3$4$k$n" in *[\'\"\(\)\*]*) return 1;; esac
  [ -n "$3" ] && [ -n "$4" ] || return 1
  [[ "$b" =~ $ref ]] || b=""
  [[ "$d" =~ $ref ]] || d=""
  { [ -n "$d" ] && [ "$b" != "$d" ]; } || b=""
  jq --arg b "$b" --arg d "$d" --arg w "$3" --arg g "$4" --arg k "$k" --arg n "$n" '
    (if $d == "" then .permissions |= map_values(map(select(contains("__DEFAULT__") | not))) else . end)
    | (if $b == "" then .permissions.allow |= map(select(startswith("Bash(git push") | not)) else . end)
    | walk(if type == "string"
           then gsub("__BRANCH__"; $b) | gsub("__DEFAULT__"; $d) | gsub("__WORKTREE__"; $w) | gsub("__GUARD__"; $g)
             | gsub("__KIT__"; $k) | gsub("__NODE__"; $n)
           else . end)'
}

# Environment of a Codex worker's commands (cdamux `CODEX_WORKER_ENV`): git and gh run
# outside the sandbox, and an editor or pager they open could be driven through
# `write_stdin` (no hook) into a shell escape.
ORCH_CODEX_ENV="GIT_EDITOR=false GIT_SEQUENCE_EDITOR=false GH_EDITOR=false EDITOR=false VISUAL=false GIT_PAGER=cat GH_PAGER=cat PAGER=cat GIT_TERMINAL_PROMPT=0 GH_PROMPT_DISABLED=1"
export ORCH_CODEX_ENV

# First Codex release whose hooks honour `onFailure: "block"` (cdamux CODEX_MIN_VERSION):
# older ones ignore it, and a guard that crashes or times out would let the call run.
ORCH_CODEX_MIN_VERSION=0.173.0
# True when $1 (`codex --version`) is `codex-cli X.Y.Z` >= ORCH_CODEX_MIN_VERSION
# (pre-releases refused).
orch_codex_version_ok() {
  local re='^codex-cli ([0-9]+)\.([0-9]+)\.([0-9]+)$' a b c x y z
  [[ "$1" =~ $re ]] || return 1
  a=$((10#${BASH_REMATCH[1]})) b=$((10#${BASH_REMATCH[2]})) c=$((10#${BASH_REMATCH[3]}))
  IFS=. read -r x y z <<<"$ORCH_CODEX_MIN_VERSION"
  (( a > x || (a == x && (b > y || (b == y && c >= z))) ))
}

# Codex worker home (ADR-019 amendment 2026-12-08, same rules as cdamux
# `with_codex_boundary`): render $ORCH_REPO/.orch/run/codex-<worktree>/ (outside the
# worktree: the sandbox cannot write it) for worktree $1 from the rendered Claude settings
# $2, whose allowlist and push guard arguments the Codex guard reuses: config.toml (no
# approvals, permission profile `cdamux_worker` = workspace + <dir>.tmp writes, system temp
# dirs denied, secret dirs unreadable, no network, no web search, the repo untrusted, the
# commands' editor / pager / TMPDIR set), hooks.json (the guard first, fail closed,
# then the user's cdamux hooks), the exec-policy rules, a link to the user's auth.json.
# Prints the dir; fails when a path cannot go into TOML.
orch_codex_home() {
  local wt="$1" sf="$2" dir tdir cmd user="${CODEX_HOME:-$HOME/.codex}" main="" d u='{}'
  tdir="$(dirname "$ORCH_SETTINGS_TEMPLATE")"
  dir="$ORCH_REPO/.orch/run/codex-$(command -p basename "$wt")"
  wt="$(cd "$wt" && pwd -P)" || return 1
  main="$(git -C "$wt" rev-parse --path-format=absolute --git-common-dir 2>/dev/null)" && main="$(dirname "$main")"
  [ "$main" != "$wt" ] || main="" # not a linked worktree: one [projects] table
  case "$wt$main$HOME$user$dir$sf" in *[\"\\\'$'\n']*) return 1;; esac
  cp -f -- "$tdir/worker-codex-guard.mjs" "$(dirname "$sf")/worker-codex-guard.mjs" || return 1
  # The push guard command of the settings, pointed at the Codex guard + the allowlist file.
  cmd="$(jq -r '.hooks.PreToolUse[0].hooks[0].command' "$sf")" || return 1
  case "$cmd" in *"/worker-push-guard.mjs' "*" || exit 2") ;; *) return 1;; esac
  cmd="${cmd%%/worker-push-guard.mjs*}/worker-codex-guard.mjs${cmd#*/worker-push-guard.mjs}"
  cmd="${cmd% || exit 2} '$sf' || exit 2"
  # The commands' temp dir: the system ones are denied (review of #504).
  mkdir -p "$dir/rules" "$dir.tmp" && chmod 700 "$dir" "$dir.tmp" || return 1
  {
    printf 'approval_policy = "never"\ndefault_permissions = "cdamux_worker"\nweb_search = "disabled"\n'
    printf 'cli_auth_credentials_store = "file"\n\n[features]\nhooks = true\n\n'
    printf '[permissions.cdamux_worker]\nextends = ":workspace"\n\n[permissions.cdamux_worker.network]\nenabled = false\n\n'
    printf '[permissions.cdamux_worker.filesystem]\n":tmpdir" = "deny"\n":slash_tmp" = "deny"\n"%s" = "write"\n' "$dir.tmp"
    for d in "$HOME/.ssh" "$HOME/.gnupg" "$HOME/.aws" "$HOME/.config/gh" "$HOME/.codex" "$user" "$dir"; do
      printf '"%s" = "deny"\n' "$d"
    done | awk '!seen[$0]++'
    for d in "$wt" ${main:+"$main"}; do printf '\n[projects."%s"]\ntrust_level = "untrusted"\n' "$d"; done
    printf '\n[shell_environment_policy.set]\n'
    for d in $ORCH_CODEX_ENV TMPDIR="$dir.tmp" TMP="$dir.tmp" TEMP="$dir.tmp"; do printf '%s = "%s"\n' "${d%%=*}" "${d#*=}"; done
  } >"$dir/config.toml" || return 1
  [ -f "$user/hooks.json" ] && u="$(jq -c . "$user/hooks.json" 2>/dev/null)" || u='{}'
  jq -n --arg g "$cmd" --argjson u "$u" '
    (($u.hooks // {}) | with_entries(.value |= map(select(any(.hooks[]?; (.command? // "") | contains("/cdamux/hooks/")))))
      | with_entries(select(.value | length > 0))) as $k
    | {hooks: ($k + {PreToolUse: ([{hooks: [{type: "command", command: $g, timeout: 30, onFailure: "block"}]}]
        + ($k.PreToolUse // []))})}' >"$dir/hooks.json" || return 1
  cp -f -- "$tdir/worker-codex.rules" "$dir/rules/cdamux-worker.rules" || return 1
  if [ -f "$user/auth.json" ] && [ ! -e "$dir/auth.json" ] && [ ! -L "$dir/auth.json" ]; then
    ln -s "$user/auth.json" "$dir/auth.json"
  fi
  printf '%s\n' "$dir"
}

# _orch_agent_exec as agent id $3 (unset when empty), never as orch: the agent's
# cdamux hooks and `cdamux msg` default to CDAMUX_AGENT_ID, which is orch's own id.
_orch_agent_exec_as() {
  (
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
      # `exec -` reads the prompt from stdin. The boundary is the rendered CODEX_HOME
      # (orch_codex_home); no --sandbox flag: it would replace the permission profile.
      # shellcheck disable=SC2086 # ORCH_CODEX_ENV: plain NAME=value words
      (cd "$wt" && env CODEX_HOME="${ORCH_AGENT_SETTINGS:?}" $ORCH_CODEX_ENV "${bin[@]}" exec \
        --dangerously-bypass-hook-trust ${tf[@]+"${tf[@]}"} - <"$prompt_file")
      ;;
    agent|cursor-agent)
      # --print --trust: skip the workspace-trust prompt; never a bypass flag (ADR-019).
      # Unapproved shell commands are still rejected; the allowlist lives in
      # ~/.cursor/cli-config.json (no per-branch rules).
      (cd "$wt" && "${bin[@]}" -p --trust ${tf[@]+"${tf[@]}"} "$(cat "$prompt_file")")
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
    declare -f _orch_agent_exec _orch_agent_exec_as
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
