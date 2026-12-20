#!/usr/bin/env bash
# cdamux-hooks wire|unwire in packaged mode (the Nix layout: PACKAGED=1 and a `cda-hook`
# link next to the script) and checkout mode, driven against temp config dirs only — never
# the live config, never the kit checkout.
set -euo pipefail
cd "$(dirname "$0")"
CHECKOUT="$PWD"
fail() { echo "FAIL: $*" >&2; exit 1; }

# The hook binary: CDA_HOOK (verify.sh builds it), else a workspace build.
CH="${CDA_HOOK:-}"
if [ -z "$CH" ]; then
  (cd .. && cargo build -q -p cda-hook) || fail "cannot build cda-hook"
  CH="$(cd .. && cd "${CARGO_TARGET_DIR:-target}" && pwd -P)/debug/cda-hook"
fi

tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"' EXIT
export HOME="$tmp/home" CLAUDE_CONFIG_DIR="$tmp/claude" CURSOR_HOME="$tmp/cursor" \
  XDG_CONFIG_HOME="$tmp/xdg" XDG_DATA_HOME="$tmp/data" CODEX_HOME="$tmp/codex" GROK_HOME="$tmp/grok"
mkdir -p "$HOME" "$CLAUDE_CONFIG_DIR" "$CURSOR_HOME" "$XDG_CONFIG_HOME/opencode" "$CODEX_HOME" "$GROK_HOME"
S="$CLAUDE_CONFIG_DIR/settings.json" C="$CURSOR_HOME/hooks.json"
OCL="$XDG_CONFIG_HOME/opencode/plugins/cdamux-subagent.js"
STABLE="$XDG_DATA_HOME/cdamux/hooks"

# fake store dir: the package layout (script with PACKAGED=1, opencode plugin, cda-hook link)
PKG="$tmp/store/share/cdamux/hooks"
mkdir -p "$PKG"; cp opencode-subagent.js "$PKG/"
sed 's/^PACKAGED=0$/PACKAGED=1/' cdamux-hooks > "$PKG/cdamux-hooks"
grep -q '^PACKAGED=1$' "$PKG/cdamux-hooks" || fail "no PACKAGED=0 line for the Nix package to flip"
ln -s "$CH" "$PKG/cda-hook"
wire() { bash "$PKG/cdamux-hooks" "$@" >"$tmp/out" 2>&1 || { cat "$tmp/out" >&2; fail "cdamux-hooks $*"; }; }
claude_cmds='[.hooks[][].hooks[]? | (.command // empty)]'
cursor_cmds='[.hooks[][].command]'
n() { jq --arg m "$2" "$3 | map(select(contains(\$m))) | length" "$1"; }
# cdamux commands (containing /cdamux/hooks/) that still name node or a .js hook
# (the random mktemp prefix is stripped first: `tmp.jsXXXX` would match `\.js`)
nodeish() { jq --arg t "$tmp" "$2 | map(select(contains(\"/cdamux/hooks/\") and (sub(\$t; \"\") | test(\"node|\\\\.js\")))) | length" "$1"; }

# existing config: kiss + foreign + an old node-era cdamux entry in each file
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

[ "$(n "$S" /old/kit/ "$claude_cmds")" = 0 ] && [ "$(n "$C" /old/kit/ "$cursor_cmds")" = 0 ] || fail "old node entries kept"
[ "$(n "$S" "$PKG/cda-hook" "$claude_cmds")" = 9 ] || fail "claude: expected 9 cdamux entries on the store path (incl. SessionEnd, PreToolUse)"
# PreToolUse runs before every tool call of every session: no hook process without an agent id.
pt="$(jq -r '.hooks.PreToolUse[-1].hooks[0].command' "$S")"
printf '{}' | env -u CDAMUX_AGENT_ID PATH=/nonexistent /bin/sh -c "$pt" || fail "PreToolUse must exit 0 outside cdamux"
[ "$(n "$C" "$STABLE/cda-hook" "$cursor_cmds")" = 12 ] || fail "cursor: expected 12 cdamux entries on the stable path"
CX="$CODEX_HOME/hooks.json"
[ "$(n "$CX" "$STABLE/cda-hook" "$claude_cmds")" = 6 ] || fail "codex: expected 6 cdamux entries on the stable path (incl. PreToolUse)"
cpt="$(jq -r '.hooks.PreToolUse[-1].hooks[0].command' "$CX")"
printf '{}' | env -u CDAMUX_AGENT_ID PATH=/nonexistent /bin/sh -c "$cpt" || fail "codex PreToolUse must exit 0 outside cdamux"
GX="$GROK_HOME/hooks/cdamux.json"
[ "$(n "$GX" "$STABLE/cda-hook" "$claude_cmds")" = 6 ] || fail "grok: expected 6 cdamux entries in hooks/cdamux.json"
gpt="$(jq -r '.hooks.PreToolUse[0].hooks[0].command' "$GX")"
printf '{}' | env -u CDAMUX_AGENT_ID PATH=/nonexistent /bin/sh -c "$gpt" || fail "grok PreToolUse must exit 0 outside cdamux"
# PRD-533: no cdamux entry names node or a .js hook (the opencode plugin file excepted).
for f in "$S:$claude_cmds" "$C:$cursor_cmds" "$CX:$claude_cmds" "$GX:$claude_cmds"; do
  [ "$(nodeish "${f%%:*}" "${f#*:}")" = 0 ] || fail "${f%%:*}: a cdamux entry still runs node"
done
[ "$(n "$S" cda-kiss "$claude_cmds")" = 1 ] && [ "$(n "$C" cda-kiss "$cursor_cmds")" = 1 ] || fail "kiss entry changed"
[ "$(n "$S" "echo mine" "$claude_cmds")" = 1 ] && [ "$(n "$C" "echo mine" "$cursor_cmds")" = 1 ] || fail "foreign entry lost"
jq -e '.model == "opus" and .hooks.Stop[0].hooks[0].prompt == "keep"' "$S" >/dev/null || fail "other settings lost"

# the written command runs the packaged cda-hook with no node anywhere (outside tmux: exit 0)
ss="$(jq -r '.hooks.SessionStart[-1].hooks[0].command' "$S")"
case "$ss" in "\"$PKG/cda-hook\" session-start") ;; *) fail "unexpected command: $ss";; esac
printf '{"hook_event_name":"SessionStart","session_id":"x"}' | env -u TMUX PATH=/nonexistent /bin/sh -c "$ss" || fail "hook command failed"
st="$(jq -r '.hooks.Stop[-1].hooks[0].command' "$S")"
printf '{"hook_event_name":"Stop"}' | env -u TMUX -u CDAMUX_AGENT_ID PATH=/nonexistent /bin/sh -c "$st" || fail "status hook command failed"

# no target: a tool without a config dir is skipped
rm -rf "$CURSOR_HOME"; wire wire; [ ! -e "$CURSOR_HOME" ] || fail "cursor config dir created"; mkdir -p "$CURSOR_HOME"; cp "$tmp/c1" "$C"

wire unwire
[ "$(n "$S" /cdamux/hooks/ "$claude_cmds")" = 0 ] && [ "$(n "$C" /cdamux/hooks/ "$cursor_cmds")" = 0 ] || fail "cdamux entries left after unwire"
jq -e '.hooks.SubagentStart == null and .hooks.SubagentStop == null' "$S" >/dev/null || fail "empty events left"
[ "$(n "$CX" /cdamux/hooks/ "$claude_cmds")" = 0 ] && jq -e '.hooks.PreToolUse == null' "$CX" >/dev/null \
  || fail "codex cdamux entries left after unwire"
[ "$(n "$S" cda-kiss "$claude_cmds")" = 1 ] && [ "$(n "$C" "echo mine" "$cursor_cmds")" = 1 ] || fail "unwire touched kiss/foreign"
[ ! -L "$OCL" ] || fail "opencode plugin link left after unwire"

# checkout mode (a copy of the hooks dir, so the kit checkout gets no link): wire links
# `<dir>/cda-hook` to the binary it finds and writes that path.
CK="$tmp/kit/cdamux/hooks"
mkdir -p "$CK"; cp "$CHECKOUT/cdamux-hooks" "$CHECKOUT/opencode-subagent.js" "$CK/"
CDA_HOOK="$CH" bash "$CK/cdamux-hooks" wire claude >/dev/null
[ "$(readlink "$CK/cda-hook")" = "$CH" ] || fail "checkout wire must link cda-hook to the binary"
jq -e --arg c "\"$CK/cda-hook\" subagent claude" '[.hooks.SubagentStart[].hooks[].command] | index($c)' "$S" >/dev/null \
  || fail "checkout command wrong"
[ "$(n "$S" "$PKG/" "$claude_cmds")" = 0 ] || fail "checkout wire kept store entries"
# no binary anywhere: one line, exit 0, nothing rewired
mkdir -p "$tmp/nohook"; ln -s "$(command -v jq)" "$tmp/nohook/jq"; ln -s "$(command -v dirname)" "$tmp/nohook/dirname"
rm "$CK/cda-hook"; cp "$S" "$tmp/s2"
out="$(env -u CDA_HOOK PATH="$tmp/nohook" "$BASH" "$CK/cdamux-hooks" wire claude)" || fail "wire without cda-hook must exit 0"
case "$out" in *"cda-hook not found"*) ;; *) fail "wire without cda-hook must say so, got: $out";; esac
cmp -s "$S" "$tmp/s2" || fail "wire without cda-hook changed the settings"
# an older cda-hook on PATH (no `status`, exits 2) is skipped, never linked
printf '#!/bin/sh\nexit 2\n' > "$tmp/nohook/cda-hook"; chmod +x "$tmp/nohook/cda-hook"
out="$(env -u CDA_HOOK PATH="$tmp/nohook" "$BASH" "$CK/cdamux-hooks" wire claude 2>&1)" || fail "wire with an old cda-hook must exit 0"
case "$out" in *"older build"*"cda-hook not found"*) ;; *) fail "wire must skip an old cda-hook, got: $out";; esac
[ ! -e "$CK/cda-hook" ] || fail "wire linked an old cda-hook"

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
[ "$(n "$AGY" "$STABLE/cda-hook" '[.cdamux[][].command]')" = 4 ] || fail "antigravity: expected 4 cdamux commands"
jq -e '.cdamux.SessionStart and .cdamux.PreInvocation and .cdamux.PostInvocation and .cdamux.Stop' "$AGY" >/dev/null \
  || fail "antigravity missing named events"
wire unwire antigravity
jq -e '.cdamux == null' "$AGY" >/dev/null || fail "empty cdamux named hook left"
jq -e '.reminder.PreInvocation[0].command == "echo mine"' "$AGY" >/dev/null || fail "unwire touched foreign named hook"

echo "ok: cdamux-hooks wire/unwire"
