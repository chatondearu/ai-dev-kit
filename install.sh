#!/usr/bin/env bash
# install.sh — link this kit's assets into one or more AI agents (portable, no Nix).
#
# Skills use the shared SKILL.md format, so the SAME canonical skills/ tree is
# linked into every detected agent. Only the install location differs per tool.
# Each tool's root honors its own env var first, then the conventional default:
#   Cursor       ${CURSOR_HOME:-~/.cursor}/skills
#   Claude       ${CLAUDE_CONFIG_DIR:-~/.claude}/skills
#   opencode     ${XDG_CONFIG_HOME:-~/.config}/opencode/skills
#   agents       ${AGENTS_HOME:-~/.agents}/skills   (universal; opencode also reads this)
#   antigravity  ${GEMINI_HOME:-~/.gemini}/config/skills  (App + CLI; binary `agy`)
#   grok         ${GROK_HOME:-~/.grok}/hooks              (hooks only; skills via Claude/Cursor compat)
#
# Cursor-specific assets (subagents, local plugins) → ~/.cursor only; rules/ are
# not copied — paste rules/*.md into Cursor Settings → Rules for AI manually.
# Claude: assembled rules/ → claude/CLAUDE.md → ${CLAUDE_CONFIG_DIR:-~/.claude}/CLAUDE.md
# Skills may live in nested folders (skills/core/foo/); installers flatten by
# skill directory name (each dir containing SKILL.md).
#
# Idempotent: re-running fixes/refreshes links. Existing non-symlink targets are
# backed up to <target>.bak-<timestamp> unless --force is given.
#
# Usage:
#   ./install.sh [--dry-run] [--force] [--uninstall] [--no-hooks]
#                [--cursor|--no-cursor] [--claude|--no-claude]
#                [--opencode|--no-opencode] [--agents|--no-agents]
#                [--antigravity|--no-antigravity] [--grok|--no-grok]
#                [--cursor-home DIR] [--cdamux-hooks] [--cdamux-nav-bind]
#
# Hooks: unless --no-hooks, the kiss code-attitude ruleset is wired into each
# enabled tool's lifecycle hooks (needs jq; merge is idempotent). Cursor:
# sessionStart + beforeSubmitPrompt. Claude Code: SessionStart, SubagentStart,
# UserPromptSubmit. opencode: kiss.mjs plugin. Antigravity: named hook `kiss` in
# ~/.gemini/config/hooks.json (SessionStart + PreInvocation injectSteps).
# Grok Build: ~/.grok/hooks/cda-kiss.json (matcher groups). Cursor's flat hooks.json
# entries are not run by Grok. Every kiss hook runs `cda-hook kiss …` (no node, PRD-533)
# through ${XDG_STATE_HOME:-~/.local/state}/cda/bin/cda-hook, a link to $CDA_HOOK or the
# `cda-hook` on PATH, else to a `cargo build --release -p cda-hook` made there; with
# neither, one warning and the kiss hooks stay unwired.
# When the Claude settings already run kiss or cdamux hooks from the Nix store
# (cda.aitools kissHooks / cdamux.hooks), that set is skipped with a warning unless --force.
# --cdamux-hooks (opt-in) also wires the cdamux adapters (sub-agent ledger +
# session id capture + agent status, cdamux/docs/subagents.md) into each enabled
# tool: Claude, Cursor, opencode, Codex, Antigravity, Grok. --uninstall removes them.
# --cdamux-nav-bind (opt-in) installs a managed tmux fragment
# ($CDA_AITOOLS_HOME/tmux-nav-bind.conf) and a marked source-file line in
# ~/.tmux.conf for Alt-N → cdamux nav. --uninstall removes both.
#
# Tool selection: a tool defaults to ON when its config dir exists (Cursor is
# always considered). --<tool> forces ON, --no-<tool> forces OFF. The universal
# --agents target is OFF unless requested. Antigravity auto-on when ~/.gemini
# exists. Grok auto-on when ~/.grok (or $GROK_HOME) exists.
set -euo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
DRY=0; FORCE=0; UNINSTALL=0; HOOKS=1; CDAMUX_HOOKS=0; CDAMUX_NAV_BIND=0
# Per-tool install roots: honor each tool's own env var first, fall back to the
# conventional default. XDG is only used where the tool natively reads it
# (opencode); Claude/Cursor don't follow XDG, so we don't force it on them.
CURSOR_HOME="${CURSOR_HOME:-$HOME/.cursor}"
XDG="${XDG_CONFIG_HOME:-$HOME/.config}"
CLAUDE_HOME="${CLAUDE_CONFIG_DIR:-$HOME/.claude}"
GEMINI_HOME="${GEMINI_HOME:-$HOME/.gemini}"
GROK_HOME="${GROK_HOME:-$HOME/.grok}"
AGENTS_HOME="${AGENTS_HOME:-$HOME/.agents}"
AITOOLS_HOME="${CDA_AITOOLS_HOME:-$XDG/cda-aitools}"
NAV_BIND_SRC="$REPO_DIR/aitools/templates/tmux-nav-bind.conf"
NAV_BIND_FRAG="$AITOOLS_HOME/tmux-nav-bind.conf"
NAV_BIND_BEGIN="# BEGIN cda-aitools nav-bind"
NAV_BIND_END="# END cda-aitools nav-bind"
TMUX_CONF="${TMUX_CONF:-$HOME/.tmux.conf}"

# tri-state per tool in WANT_<tool>: "" = auto, 1 = on, 0 = off (no `declare -A`: bash 3.2)
WANT_cursor=""; WANT_claude=""; WANT_opencode=""; WANT_agents=""; WANT_antigravity=""; WANT_grok=""
want_set() { printf -v "WANT_$1" '%s' "$2"; }

log() { printf '%s\n' "$*"; }
run() { if [ "$DRY" = 1 ]; then printf 'DRY  %s\n' "$*"; else eval "$*"; fi; }

link_one() {
  local src="$1" target="$2" parent
  parent="$(dirname "$target")"
  if [ -L "$target" ] && [ "$(readlink -f "$target")" = "$(readlink -f "$src")" ]; then
    log "ok   $target"; return
  fi
  run "mkdir -p \"$parent\""
  if [ -e "$target" ] || [ -L "$target" ]; then
    if [ "$FORCE" = 1 ]; then run "rm -rf \"$target\""
    else
      local bak="$target.bak-$(date +%Y%m%d%H%M%S)"
      log "back $target -> $bak"; run "mv \"$target\" \"$bak\""
    fi
  fi
  run "ln -s \"$src\" \"$target\""
  log "link $target -> $src"
}

unlink_one() {
  local src="$1" target="$2"
  if [ -L "$target" ] && [ "$(readlink -f "$target")" = "$(readlink -f "$src")" ]; then
    run "rm \"$target\""; log "rm   $target"
  fi
}

# link (or unlink) every immediate child of $1 into directory $2
apply_children() {
  local srcdir="$1" destdir="$2" path name
  [ -d "$srcdir" ] || return 0
  for path in "$srcdir"/*; do
    [ -e "$path" ] || continue
    name="$(basename "$path")"
    if [ "$UNINSTALL" = 1 ]; then unlink_one "$path" "$destdir/$name"
    else link_one "$path" "$destdir/$name"; fi
  done
}

# Link every directory under $srcdir that contains SKILL.md (flattened by name).
link_skill_tree() {
  local srcdir="$1" destdir="$2" skill_md skill_dir skill_name
  [ -d "$srcdir" ] || return 0
  while IFS= read -r skill_md; do
    [ -n "$skill_md" ] || continue
    skill_dir="$(dirname "$skill_md")"
    skill_name="$(basename "$skill_dir")"
    if [ "$UNINSTALL" = 1 ]; then unlink_one "$skill_dir" "$destdir/$skill_name"
    else link_one "$skill_dir" "$destdir/$skill_name"; fi
  done < <(find "$srcdir" -name SKILL.md -type f 2>/dev/null | sort)
}

assemble_claude_md() {
  local script="$REPO_DIR/scripts/assemble-claude-md.sh"
  [ -x "$script" ] || chmod +x "$script" 2>/dev/null || true
  if [ "$DRY" = 1 ]; then
    log "DRY  $script"
    return
  fi
  bash "$script"
}

skill_dir_for() {
  case "$1" in
    cursor) printf '%s/skills' "$CURSOR_HOME";;
    claude) printf '%s/skills' "$CLAUDE_HOME";;
    opencode) printf '%s/opencode/skills' "$XDG";;
    agents) printf '%s/skills' "$AGENTS_HOME";;
    antigravity) printf '%s/config/skills' "$GEMINI_HOME";;
  esac
}

# --- kiss code-attitude hooks -------------------------------------------------
# Wire the always-on KISS ruleset into a tool's lifecycle hooks (merge, never
# clobber; idempotent; needs jq). Claude: settings.json SessionStart/Subagent/
# UserPromptSubmit. Cursor: hooks.json sessionStart/beforeSubmitPrompt.
KISS_HOOKS_DIR="$REPO_DIR/skills/quality/cda-kiss/hooks"
KISS_SKILL="$REPO_DIR/skills/quality/cda-kiss/SKILL.md"
KISS_MATCH="cda-kiss/"  # old node entries, checkout and store commands all contain it
KIT_STATE="${XDG_STATE_HOME:-$HOME/.local/state}/cda"
KISS_BIN="$KIT_STATE/bin/cda-hook"
KISS_READY=""  # "" = not resolved yet, 1 = $KISS_BIN runs `cda-hook kiss`, 0 = none
# Same text as kiss-hooks writes into the Claude settings: Grok loads those too, and
# identical commands dedupe with the grok file.
kiss_cmd() { printf '"%s" kiss %s "%s"' "$KISS_BIN" "$1" "$KISS_SKILL"; }

# A cda-hook older than the kiss port (#536) exits 2 on `kiss`.
kiss_hook_ok() { [ -x "$1" ] && "$1" kiss subagent </dev/null >/dev/null 2>&1; }

# Point $KISS_BIN at a cda-hook with `kiss`, once per run: $CDA_HOOK, PATH, else a release
# build into the kit state dir (ADR-001: the kit's own binary), else an earlier build.
resolve_kiss_hook() {
  [ -z "$KISS_READY" ] || return "$((1 - KISS_READY))"
  KISS_READY=0
  if [ "$DRY" = 1 ]; then log "DRY  resolve cda-hook → $KISS_BIN"; KISS_READY=1; return 0; fi
  local c
  for c in "${CDA_HOOK:-}" "$(command -v cda-hook 2>/dev/null || true)"; do
    case "$c" in /*) ;; *) continue;; esac
    # The link itself (state bin on PATH, under any spelling) would point at itself.
    [ "$(cd "$(dirname "$c")" 2>/dev/null && pwd -P)/$(basename "$c")" != \
      "$(cd "$KIT_STATE/bin" 2>/dev/null && pwd -P)/cda-hook" ] || continue
    if kiss_hook_ok "$c"; then
      mkdir -p "$KIT_STATE/bin"; ln -sfn "$c" "$KISS_BIN"; log "link $KISS_BIN -> $c"
      KISS_READY=1; return 0
    fi
    log "skip $c: no cda-hook kiss (older build)"
  done
  if command -v cargo >/dev/null 2>&1; then
    log "build cda-hook → $KIT_STATE/target (cargo build --release -p cda-hook)"
    if cargo build -q --release -p cda-hook --manifest-path "$REPO_DIR/cdamux/Cargo.toml" \
        --target-dir "$KIT_STATE/target" && kiss_hook_ok "$KIT_STATE/target/release/cda-hook"; then
      mkdir -p "$KIT_STATE/bin"; ln -sfn "$KIT_STATE/target/release/cda-hook" "$KISS_BIN"
      KISS_READY=1; return 0
    fi
  fi
  if kiss_hook_ok "$KISS_BIN"; then KISS_READY=1; return 0; fi  # an earlier build
  log "warn: cda-hook not found (PATH, CDA_HOOK, cargo) — kiss hooks not wired; nix build .#cda-hook or install cargo, then re-run"
  return 1
}

_kiss_jq_inplace() { # $1=file  $2=jq-program  (rest: --arg pairs already in program via env)
  local file="$1" prog="$2"; shift 2
  local tmp="$file.kiss.tmp"
  if jq "$@" "$prog" "$file" > "$tmp" 2>/dev/null; then mv "$tmp" "$file"
  else rm -f "$tmp"; log "warn: $file is not valid JSON — left unchanged, hooks not (un)wired"; return 1; fi
}

# Claude kiss hooks + status line: shared with the Nix kissHooks activation.
# No cda-hook: also strip older kiss entries (node-era ones name deleted files and would
# fail on every prompt), so "not wired" means no kiss entry at all.
wire_claude_hooks() {
  resolve_kiss_hook || { unwire_hooks "$CLAUDE_HOME/settings.json"; return 0; }
  if [ "$DRY" = 1 ]; then log "DRY  wire kiss hooks → $CLAUDE_HOME/settings.json"; return 0; fi
  CDA_HOOK="$KISS_BIN" CLAUDE_CONFIG_DIR="$CLAUDE_HOME" bash "$KISS_HOOKS_DIR/kiss-hooks" wire
}

# True when the Claude hooks of one set ($1 = cda-kiss/hooks or /cdamux/hooks/) run
# from the Nix store (cda.aitools kissHooks / cdamux.hooks): rewiring them from this
# checkout would undo the module.
claude_hooks_from_store() {
  [ "$FORCE" = 0 ] || return 1
  command -v jq >/dev/null 2>&1 || return 1
  jq -e --arg m "$1" '[.. | .command? // empty | strings | select(contains("/nix/store/") and contains($m))]
    | length > 0' "$CLAUDE_HOME/settings.json" >/dev/null 2>&1 || return 1
  log "warn: Claude $1 hooks come from the Nix store (cda.aitools) — skipped; --force rewires them to this checkout"
}

wire_cursor_hooks() {
  local f="$CURSOR_HOME/hooks.json"
  command -v jq >/dev/null 2>&1 || { log "skip kiss hooks (cursor): jq not found"; return 0; }
  resolve_kiss_hook || { unwire_hooks "$f"; return 0; }
  if [ "$DRY" = 1 ]; then log "DRY  wire kiss hooks → $f"; return 0; fi
  mkdir -p "$CURSOR_HOME"; [ -f "$f" ] || printf '{"version":1,"hooks":{}}\n' > "$f"
  _kiss_jq_inplace "$f" '
    def strip(ev): (.hooks[ev] // []) | map(select((.command? // "") | contains($dir) | not));
    .version //= 1 | .hooks //= {}
    | .hooks.sessionStart       = (strip("sessionStart")       + [{command:$act, timeout:5}])
    | .hooks.beforeSubmitPrompt = (strip("beforeSubmitPrompt") + [{command:$trk, timeout:5}])
  ' --arg dir "$KISS_MATCH" --arg act "$(kiss_cmd activate)" --arg trk "$(kiss_cmd mode-tracker)" \
    || return 0
  log "hook $f (kiss: sessionStart/beforeSubmitPrompt)"
}

wire_grok_hooks() {
  local f="$GROK_HOME/hooks/cda-kiss.json"
  command -v jq >/dev/null 2>&1 || { log "skip kiss hooks (grok): jq not found"; return 0; }
  resolve_kiss_hook || { unwire_hooks "$f"; return 0; }
  if [ "$DRY" = 1 ]; then log "DRY  wire kiss hooks → $f"; return 0; fi
  mkdir -p "$(dirname "$f")"; [ -f "$f" ] || printf '{"hooks":{}}\n' > "$f"
  # No matcher: Grok's SessionStart source is "new" or "load", never Claude's names.
  _kiss_jq_inplace "$f" '
    def strip(ev): (.hooks[ev] // []) | map(select(any(.hooks[]?; (.command? // "") | contains($dir)) | not));
    .hooks //= {}
    | .hooks.SessionStart     = (strip("SessionStart")     + [{hooks:[{type:"command", command:$act, timeout:5}]}])
    | .hooks.SubagentStart    = (strip("SubagentStart")    + [{hooks:[{type:"command", command:$sub, timeout:5}]}])
    | .hooks.UserPromptSubmit = (strip("UserPromptSubmit") + [{hooks:[{type:"command", command:$trk, timeout:5}]}])
    | .hooks.PreToolUse       = (strip("PreToolUse")       + [{hooks:[{type:"command", command:$pre, timeout:5}]}])
  ' --arg dir "$KISS_MATCH" --arg act "$(kiss_cmd activate)" --arg sub "$(kiss_cmd subagent)" --arg trk "$(kiss_cmd mode-tracker)" --arg pre "$(kiss_cmd grok-pretool)" \
    || return 0
  log "hook $f (kiss: SessionStart/SubagentStart/UserPromptSubmit/PreToolUse)"
}

wire_antigravity_hooks() {
  local f="$GEMINI_HOME/config/hooks.json"
  command -v jq >/dev/null 2>&1 || { log "skip kiss hooks (antigravity): jq not found"; return 0; }
  resolve_kiss_hook || { unwire_hooks "$f"; return 0; }
  if [ "$DRY" = 1 ]; then log "DRY  wire kiss hooks → $f"; return 0; fi
  mkdir -p "$(dirname "$f")"; [ -f "$f" ] || printf '{}\n' > "$f"
  _kiss_jq_inplace "$f" '
    def drop_ours: to_entries | map(select(.value | tojson | contains($dir) | not)) | from_entries;
    drop_ours
    | .kiss = {
        SessionStart: [{type:"command", command:$act, timeout:5}],
        PreInvocation: [{type:"command", command:$trk, timeout:5}]
      }
  ' --arg dir "$KISS_MATCH" --arg act "$(kiss_cmd activate)" --arg trk "$(kiss_cmd mode-tracker)" \
    || return 0
  log "hook $f (kiss named hook: SessionStart/PreInvocation injectSteps)"
}

# cdamux adapters (opt-in): sub-agent ledger + restore-registry session id (ADR-009).
# Delegated to cdamux/hooks/cdamux-hooks (shared with the Nix package); it strips
# only entries under /cdamux/hooks/, so the cdamux SessionStart entry sits next to kiss.
cdamux_hooks() { # $1=wire|unwire  $2=claude|cursor|opencode|antigravity|codex|grok
  if [ "$DRY" = 1 ]; then log "DRY  cdamux-hooks $1 $2"; return 0; fi
  CLAUDE_CONFIG_DIR="$CLAUDE_HOME" CURSOR_HOME="$CURSOR_HOME" XDG_CONFIG_HOME="$XDG" \
    GEMINI_HOME="$GEMINI_HOME" GROK_HOME="$GROK_HOME" \
    bash "$REPO_DIR/cdamux/hooks/cdamux-hooks" "$1" "$2"
}

# Opt-in Alt-N → cdamux nav: managed fragment + marked source-file in ~/.tmux.conf (ADR-014).
# Never rewrites the whole conf; uninstall strips only the marked block + fragment.
strip_nav_bind_block() {
  local f="$1"
  [ -f "$f" ] || return 0
  if [ "$DRY" = 1 ]; then log "DRY  strip nav-bind markers ← $f"; return 0; fi
  # Drop lines between BEGIN/END markers (inclusive).
  local tmp
  tmp="$(mktemp)"
  awk -v b="$NAV_BIND_BEGIN" -v e="$NAV_BIND_END" '
    $0 == b { skip=1; next }
    skip && $0 == e { skip=0; next }
    skip { next }
    { print }
  ' "$f" >"$tmp"
  mv "$tmp" "$f"
}

ensure_nav_bind_source() {
  local f="$1" frag="$2" block
  block=$(printf '%s\nsource-file %s\n%s\n' "$NAV_BIND_BEGIN" "$frag" "$NAV_BIND_END")
  if [ -f "$f" ] && grep -qxF "$NAV_BIND_BEGIN" "$f" 2>/dev/null; then
    # Refresh path inside existing markers (idempotent).
    if [ "$DRY" = 1 ]; then log "DRY  refresh nav-bind source ← $f"; return 0; fi
    strip_nav_bind_block "$f"
  fi
  if [ "$DRY" = 1 ]; then log "DRY  append nav-bind source → $f"; return 0; fi
  if [ -f "$f" ] && [ -s "$f" ]; then
    printf '\n%s' "$block" >>"$f"
  else
    run "mkdir -p \"$(dirname "$f")\""
    printf '%s' "$block" >"$f"
  fi
  log "tmux $f ← source-file $frag"
}

cdamux_nav_bind() { # wire|unwire
  local action="$1"
  if [ "$action" = unwire ] || [ "$UNINSTALL" = 1 ]; then
    if [ "$DRY" = 1 ]; then
      log "DRY  rm nav-bind fragment $NAV_BIND_FRAG"
      log "DRY  strip nav-bind markers ← $TMUX_CONF"
      return 0
    fi
    unlink_one "$NAV_BIND_SRC" "$NAV_BIND_FRAG"
    # Also remove a copied (non-symlink) fragment left by older runs / force.
    if [ -e "$NAV_BIND_FRAG" ] || [ -L "$NAV_BIND_FRAG" ]; then
      run "rm -f \"$NAV_BIND_FRAG\""; log "rm   $NAV_BIND_FRAG"
    fi
    strip_nav_bind_block "$TMUX_CONF"
    log "unhook cdamux nav-bind"
    return 0
  fi
  if [ "$DRY" = 1 ]; then
    log "DRY  link $NAV_BIND_FRAG -> $NAV_BIND_SRC"
    log "DRY  ensure nav-bind source → $TMUX_CONF"
    return 0
  fi
  run "mkdir -p \"$AITOOLS_HOME\""
  link_one "$NAV_BIND_SRC" "$NAV_BIND_FRAG"
  ensure_nav_bind_source "$TMUX_CONF" "$NAV_BIND_FRAG"
}

unwire_hooks() { # strip the kiss entries from a tool's hook file, drop now-empty events
  local f="$1" dir="$KISS_MATCH"
  command -v jq >/dev/null 2>&1 || return 0
  [ -f "$f" ] || return 0
  if [ "$DRY" = 1 ]; then log "DRY  unwire kiss hooks ← $f"; return 0; fi
  if jq -e 'has("hooks")' "$f" >/dev/null 2>&1; then
    _kiss_jq_inplace "$f" '
      .hooks //= {}
      | .hooks |= with_entries(.value |= map(select(
          ((.command? // "") | contains($dir)) or (any(.hooks[]?; (.command? // "") | contains($dir))) | not)))
      | .hooks |= with_entries(select(.value | length > 0))
      | if (.statusLine.command? // "") | contains($dir) then del(.statusLine) else . end
    ' --arg dir "$dir" || return 0
  else
    _kiss_jq_inplace "$f" '
      to_entries | map(select(.value | tojson | contains($dir) | not)) | from_entries
    ' --arg dir "$dir" || return 0
  fi
  log "unhook $f (kiss removed)"
}

is_enabled() {
  local tool="$1"
  local w="WANT_$tool"
  case "${!w}" in
    1) return 0;; 0) return 1;;
  esac
  # auto
  case "$tool" in
    cursor) [ -d "$CURSOR_HOME" ] || [ ! -e "$CURSOR_HOME" ];;  # always
    claude) [ -d "$CLAUDE_HOME" ];;
    opencode) [ -d "$XDG/opencode" ];;
    antigravity) [ -d "$GEMINI_HOME" ];;
    grok) [ -d "$GROK_HOME" ];;
    agents) return 1;;  # opt-in only
  esac
}

main() {
  while [ $# -gt 0 ]; do
    case "$1" in
      --dry-run) DRY=1;; --force) FORCE=1;; --uninstall) UNINSTALL=1;;
      --cursor|--claude|--opencode|--agents|--antigravity|--grok) want_set "${1#--}" 1;;
      --no-cursor|--no-claude|--no-opencode|--no-agents|--no-antigravity|--no-grok) want_set "${1#--no-}" 0;;
      --hooks) HOOKS=1;; --no-hooks) HOOKS=0;;
      --cdamux-hooks) CDAMUX_HOOKS=1;;
      --cdamux-nav-bind) CDAMUX_NAV_BIND=1;;
      --cursor-home) [ $# -ge 2 ] || { log "--cursor-home needs a DIR"; exit 2; }
        CURSOR_HOME="$2"; shift;;
      -h|--help) sed -n '2,/^[^#]/{/^#/p;}' "$0"; exit 0;;  # leading comment block
      *) log "unknown arg: $1"; exit 2;;
    esac
    shift
  done
  # Re-resolve after XDG/CURSOR overrides from the CLI (AITOOLS_HOME may follow XDG).
  AITOOLS_HOME="${CDA_AITOOLS_HOME:-$XDG/cda-aitools}"
  NAV_BIND_FRAG="$AITOOLS_HOME/tmux-nav-bind.conf"
  TMUX_CONF="${TMUX_CONF:-$HOME/.tmux.conf}"

  log "kit : $REPO_DIR"
  local tool enabled=()
  for tool in cursor claude opencode agents antigravity; do
    if is_enabled "$tool"; then enabled+=("$tool"); fi
  done
  log "tools: ${enabled[*]:-none}"
  log ""

  # Shared skills → every enabled tool (nested categories flattened)
  for tool in ${enabled[@]+"${enabled[@]}"}; do  # bash 3.2: empty array + set -u
    log "# skills → $tool"
    link_skill_tree "$REPO_DIR/skills" "$(skill_dir_for "$tool")"
  done

  # Cursor-specific assets
  if is_enabled cursor; then
    log "# cursor agents / plugins"
    apply_children "$REPO_DIR/agents" "$CURSOR_HOME/agents"
    apply_children "$REPO_DIR/cursor/plugins/local" "$CURSOR_HOME/plugins/local"
  fi

  # Claude Code — global instructions from rules/
  if is_enabled claude; then
    log "# claude CLAUDE.md (from rules/)"
    if [ "$UNINSTALL" = 1 ]; then
      unlink_one "$REPO_DIR/claude/CLAUDE.md" "$CLAUDE_HOME/CLAUDE.md"
    else
      assemble_claude_md
      link_one "$REPO_DIR/claude/CLAUDE.md" "$CLAUDE_HOME/CLAUDE.md"
    fi
  fi

  # kiss code-attitude hooks → enabled tools (SessionStart inject + mode toggle)
  if [ "$HOOKS" = 1 ]; then
    if is_enabled claude; then
      log "# kiss hooks → claude"
      if [ "$UNINSTALL" = 1 ]; then unwire_hooks "$CLAUDE_HOME/settings.json"
      elif ! claude_hooks_from_store "$KISS_MATCH"; then wire_claude_hooks; fi
    fi
    if is_enabled cursor; then
      log "# kiss hooks → cursor"
      if [ "$UNINSTALL" = 1 ]; then unwire_hooks "$CURSOR_HOME/hooks.json"; else wire_cursor_hooks; fi
    fi
    if is_enabled opencode; then
      log "# kiss plugin → opencode"
      local mjs="$REPO_DIR/skills/quality/cda-kiss/opencode/kiss.mjs"
      if [ "$UNINSTALL" = 1 ]; then unlink_one "$mjs" "$XDG/opencode/plugin/kiss.mjs"
      elif resolve_kiss_hook; then link_one "$mjs" "$XDG/opencode/plugin/kiss.mjs"; fi
    fi
    if is_enabled antigravity; then
      log "# kiss hooks → antigravity"
      if [ "$UNINSTALL" = 1 ]; then unwire_hooks "$GEMINI_HOME/config/hooks.json"
      else wire_antigravity_hooks; fi
    fi
    if is_enabled grok; then
      log "# kiss hooks → grok"
      if [ "$UNINSTALL" = 1 ]; then unwire_hooks "$GROK_HOME/hooks/cda-kiss.json"
      else wire_grok_hooks; fi
    fi
  fi

  # cdamux sub-agent ledger adapters: opt-in with --cdamux-hooks, always removed by --uninstall
  if [ "$HOOKS" = 1 ]; then
    for tool in claude cursor opencode antigravity codex grok; do
      # codex and grok have no skills target here yet: their config dir alone enables their
      # cdamux hooks (grok: ~/.grok exists once Grok Build has run).
      if [ "$tool" = codex ]; then [ -d "${CODEX_HOME:-$HOME/.codex}" ] || continue
      elif [ "$tool" = grok ]; then [ -d "${GROK_HOME:-$HOME/.grok}" ] || continue
      else is_enabled "$tool" || continue; fi
      if [ "$UNINSTALL" = 1 ]; then cdamux_hooks unwire "$tool"
      elif [ "$CDAMUX_HOOKS" = 1 ]; then
        log "# cdamux hooks → $tool"
        if [ "$tool" = claude ] && claude_hooks_from_store "/cdamux/hooks/"; then continue; fi
        cdamux_hooks wire "$tool"
      fi
    done
  fi

  # Opt-in Alt-N nav bind (ADR-014); always removed by --uninstall
  if [ "$UNINSTALL" = 1 ]; then
    log "# cdamux nav-bind"
    cdamux_nav_bind unwire
  elif [ "$CDAMUX_NAV_BIND" = 1 ]; then
    log "# cdamux nav-bind"
    cdamux_nav_bind wire
  fi

  log ""
  if [ "$DRY" = 1 ]; then log "done (dry-run)"; else log "done"; fi
}

main "$@"
