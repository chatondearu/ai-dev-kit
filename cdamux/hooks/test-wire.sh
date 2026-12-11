#!/usr/bin/env bash
# cdamux-hooks wire|unwire in packaged mode (the Nix layout: a `node` next to the
# script), driven against temp config dirs only — never the live config.
set -euo pipefail
cd "$(dirname "$0")"
CHECKOUT="$PWD"

tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"' EXIT
export HOME="$tmp/home" CLAUDE_CONFIG_DIR="$tmp/claude" CURSOR_HOME="$tmp/cursor" \
  XDG_CONFIG_HOME="$tmp/xdg" XDG_DATA_HOME="$tmp/data" CODEX_HOME="$tmp/codex" GROK_HOME="$tmp/grok"
mkdir -p "$HOME" "$CLAUDE_CONFIG_DIR" "$CURSOR_HOME" "$XDG_CONFIG_HOME/opencode" "$CODEX_HOME" "$GROK_HOME"
S="$CLAUDE_CONFIG_DIR/settings.json" C="$CURSOR_HOME/hooks.json"
OCL="$XDG_CONFIG_HOME/opencode/plugins/cdamux-subagent.js"
STABLE="$XDG_DATA_HOME/cdamux/hooks"

# fake store dir: the package layout (hooks + script + node link)
PKG="$tmp/store/share/cdamux/hooks"
mkdir -p "$PKG"; cp ./*.js cdamux-hooks "$PKG/"; ln -s "$(command -v node)" "$PKG/node"
fail() { echo "FAIL: $*" >&2; exit 1; }
wire() { bash "$PKG/cdamux-hooks" "$@" >"$tmp/out" 2>&1 || { cat "$tmp/out" >&2; fail "cdamux-hooks $*"; }; }
claude_cmds='[.hooks[][].hooks[]? | (.command // empty)]'
cursor_cmds='[.hooks[][].command]'
n() { jq --arg m "$2" "$3 | map(select(contains(\$m))) | length" "$1"; }

# existing config: kiss + foreign + an old checkout cdamux entry in each file
K="/kit/skills/quality/cda-kiss/hooks/activate.js" OLD="node \"/old/kit/cdamux/hooks/claude-subagent.js\""
jq -n --arg k "node \"$K\"" --arg old "$OLD" '{model:"opus", hooks:{
  SessionStart:[{hooks:[{type:"command",command:"echo mine"}]},{hooks:[{type:"command",command:$k}]}],
  SubagentStart:[{hooks:[{type:"command",command:$old}]}],
  Stop:[{hooks:[{type:"prompt",prompt:"keep"}]}]}}' > "$S"
jq -n --arg k "node \"$K\"" --arg old "$OLD" '{version:1, hooks:{
  sessionStart:[{command:"echo mine"},{command:$k}], subagentStop:[{command:$old}]}}' > "$C"
mkdir -p "$(dirname "$OCL")"; ln -s "/old/kit/cdamux/hooks/opencode-subagent.js" "$OCL"

wire wire; cp "$S" "$tmp/s1"; cp "$C" "$tmp/c1"
wire wire
cmp -s "$S" "$tmp/s1" && cmp -s "$C" "$tmp/c1" || fail "second wire is not a no-op"
# Claude: literal store paths (the Nix module owns them); other tools: the stable link
[ "$(readlink "$STABLE")" = "$PKG" ] || fail "stable link not pointing at the package dir"
[ "$(n "$S" "$STABLE/" "$claude_cmds")" = 0 ] || fail "claude settings reference the stable link"
[ "$(readlink "$OCL")" = "$STABLE/opencode-subagent.js" ] || fail "opencode plugin not relinked to the stable path"

[ "$(n "$S" /old/kit/ "$claude_cmds")" = 0 ] && [ "$(n "$C" /old/kit/ "$cursor_cmds")" = 0 ] || fail "old checkout entries kept"
[ "$(n "$S" "$PKG/" "$claude_cmds")" = 9 ] || fail "claude: expected 9 cdamux entries on the store path (incl. SessionEnd, PreToolUse)"
# PreToolUse runs before every tool call of every session: no node without an agent id.
pt="$(jq -r '.hooks.PreToolUse[-1].hooks[0].command' "$S")"
printf '{}' | env -u CDAMUX_AGENT_ID PATH=/nonexistent /bin/sh -c "$pt" || fail "PreToolUse must exit 0 without node outside cdamux"
[ "$(n "$C" "$STABLE/" "$cursor_cmds")" = 12 ] || fail "cursor: expected 12 cdamux entries on the stable path"
CX="$CODEX_HOME/hooks.json"
[ "$(n "$CX" "$STABLE/" "$claude_cmds")" = 6 ] || fail "codex: expected 6 cdamux entries on the stable path (incl. PreToolUse)"
cpt="$(jq -r '.hooks.PreToolUse[-1].hooks[0].command' "$CX")"
printf '{}' | env -u CDAMUX_AGENT_ID PATH=/nonexistent /bin/sh -c "$cpt" || fail "codex PreToolUse must exit 0 without node outside cdamux"
GX="$GROK_HOME/hooks/cdamux.json"
[ "$(n "$GX" "$STABLE/" "$claude_cmds")" = 6 ] || fail "grok: expected 6 cdamux entries in hooks/cdamux.json"
gpt="$(jq -r '.hooks.PreToolUse[0].hooks[0].command' "$GX")"
printf '{}' | env -u CDAMUX_AGENT_ID PATH=/nonexistent /bin/sh -c "$gpt" || fail "grok PreToolUse must exit 0 without node outside cdamux"
[ "$(n "$S" cda-kiss "$claude_cmds")" = 1 ] && [ "$(n "$C" cda-kiss "$cursor_cmds")" = 1 ] || fail "kiss entry changed"
[ "$(n "$S" "echo mine" "$claude_cmds")" = 1 ] && [ "$(n "$C" "echo mine" "$cursor_cmds")" = 1 ] || fail "foreign entry lost"
jq -e '.model == "opus" and .hooks.Stop[0].hooks[0].prompt == "keep"' "$S" >/dev/null || fail "other settings lost"

# the written command runs with the packaged node (outside tmux: no-op, exit 0)
ss="$(jq -r '.hooks.SessionStart[-1].hooks[0].command' "$S")"
case "$ss" in "\"$PKG/node\" \"$PKG/session-start.js\"") ;; *) fail "unexpected command: $ss";; esac
printf '{"hook_event_name":"SessionStart","session_id":"x"}' | env -u TMUX PATH=/usr/bin:/bin sh -c "$ss" || fail "hook command failed"

# no target: a tool without a config dir is skipped
rm -rf "$CURSOR_HOME"; wire wire; [ ! -e "$CURSOR_HOME" ] || fail "cursor config dir created"; mkdir -p "$CURSOR_HOME"; cp "$tmp/c1" "$C"

wire unwire
[ "$(n "$S" /cdamux/hooks/ "$claude_cmds")" = 0 ] && [ "$(n "$C" /cdamux/hooks/ "$cursor_cmds")" = 0 ] || fail "cdamux entries left after unwire"
jq -e '.hooks.SubagentStart == null and .hooks.SubagentStop == null' "$S" >/dev/null || fail "empty events left"
[ "$(n "$CX" /cdamux/hooks/ "$claude_cmds")" = 0 ] && jq -e '.hooks.PreToolUse == null' "$CX" >/dev/null \
  || fail "codex cdamux entries left after unwire"
[ "$(n "$S" cda-kiss "$claude_cmds")" = 1 ] && [ "$(n "$C" "echo mine" "$cursor_cmds")" = 1 ] || fail "unwire touched kiss/foreign"
[ ! -L "$OCL" ] || fail "opencode plugin link left after unwire"

# checkout mode (no `node` next to the script): with-node.sh, not a bare `node`
bash "$CHECKOUT/cdamux-hooks" wire claude >/dev/null
WRAP="$(cd "$CHECKOUT/../.." && pwd)/hooks/with-node.sh"
jq -e --arg c "sh \"$WRAP\" \"$CHECKOUT/claude-subagent.js\"" '[.hooks.SubagentStart[].hooks[].command] | index($c)' "$S" >/dev/null \
  || fail "checkout command wrong"
[ "$(n "$S" "$PKG/" "$claude_cmds")" = 0 ] || fail "checkout wire kept store entries"

! bash "$PKG/cdamux-hooks" bogus >/dev/null 2>&1 || fail "unknown action accepted"

# Antigravity: named hook objects in ~/.gemini/config/hooks.json (not Cursor's .hooks).
export GEMINI_HOME="$tmp/gemini"
mkdir -p "$GEMINI_HOME/config"
AGY="$GEMINI_HOME/config/hooks.json"
jq -n '{reminder:{PreInvocation:[{type:"command",command:"echo mine"}]}}' > "$AGY"
wire wire antigravity
cp "$AGY" "$tmp/agy1"
wire wire antigravity
cmp -s "$AGY" "$tmp/agy1" || fail "antigravity second wire is not a no-op"
jq -e '.reminder.PreInvocation[0].command == "echo mine"' "$AGY" >/dev/null || fail "foreign named hook lost"
[ "$(n "$AGY" "$STABLE/" '[.cdamux[][].command]')" = 4 ] || fail "antigravity: expected 4 cdamux commands"
jq -e '.cdamux.SessionStart and .cdamux.PreInvocation and .cdamux.PostInvocation and .cdamux.Stop' "$AGY" >/dev/null \
  || fail "antigravity missing named events"
wire unwire antigravity
jq -e '.cdamux == null' "$AGY" >/dev/null || fail "empty cdamux named hook left"
jq -e '.reminder.PreInvocation[0].command == "echo mine"' "$AGY" >/dev/null || fail "unwire touched foreign named hook"

echo "ok: cdamux-hooks wire/unwire"
