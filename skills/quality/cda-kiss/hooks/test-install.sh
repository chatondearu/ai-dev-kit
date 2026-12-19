#!/usr/bin/env bash
# install.sh — hook-wiring test: drives the real CLI against temp config dirs only.
set -euo pipefail
cd "$(dirname "$0")/../../../.."   # repo root

tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"' EXIT
export HOME="$tmp/home" CLAUDE_CONFIG_DIR="$tmp/claude" CURSOR_HOME="$tmp/cursor" XDG_CONFIG_HOME="$tmp/xdg" \
  XDG_STATE_HOME="$tmp/state"
# Isolate from host companion root (direnv often sets CDA_AITOOLS_HOME).
unset CDA_AITOOLS_HOME
export CDA_AITOOLS_HOME="$tmp/xdg/cda-aitools"
mkdir -p "$HOME" "$CLAUDE_CONFIG_DIR" "$CURSOR_HOME"
# K: in every kiss hook command (`"<cda-hook>" kiss <hook> "<kit>/…/SKILL.md"`).
S="$CLAUDE_CONFIG_DIR/settings.json" C="$CURSOR_HOME/hooks.json" K="$PWD/skills/quality/cda-kiss/SKILL.md"
KB="$XDG_STATE_HOME/cda/bin/cda-hook"

fail() { echo "FAIL: $*" >&2; exit 1; }
# The binary: CDA_HOOK (verify.sh builds it), else a workspace build.
if [ -z "${CDA_HOOK:-}" ]; then
  (cd cdamux && cargo build -q -p cda-hook) || fail "cannot build cda-hook"
  CDA_HOOK="$(cd cdamux && cd "${CARGO_TARGET_DIR:-target}" && pwd -P)/debug/cda-hook"
fi
export CDA_HOOK
# A `node` that leaves a mark: neither install.sh nor the hooks may run it.
mkdir -p "$tmp/nodeshim"; printf '#!/bin/sh\ntouch "%s/node-ran"\nexit 1\n' "$tmp" > "$tmp/nodeshim/node"
chmod +x "$tmp/nodeshim/node"; export PATH="$tmp/nodeshim:$PATH"
SH=bash; [ -x /bin/bash ] && SH=/bin/bash  # stock bash (3.2 on macOS) must work
inst() { "$SH" ./install.sh --claude --cursor --no-opencode "$@" >"$tmp/out" 2>&1 || { cat "$tmp/out" >&2; fail "install.sh $*"; }; }
count() { jq --arg k "$K" "[$2 | select(contains(\$k))] | length" "$1"; }
claude_cmds='.hooks[][].hooks[]? | (.command // empty)'
cursor_cmds='.hooks[][].command'

# pre-existing user config: a key + a foreign hook in each file
# (the Stop hook is type "prompt": it has no .command)
echo '{"model":"opus","hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo mine"}]}],"Stop":[{"hooks":[{"type":"prompt","prompt":"keep"}]}]}}' > "$S"
echo '{"version":1,"hooks":{"sessionStart":[{"command":"echo mine"}]}}' > "$C"

inst; inst   # second run must be a no-op
[ "$(jq -r .model "$S")" = opus ] || fail "model key lost"
jq -e '[.hooks.SessionStart[].hooks[].command] | index("echo mine")' "$S" >/dev/null || fail "foreign claude hook lost"
jq -e '[.hooks.sessionStart[].command] | index("echo mine")' "$C" >/dev/null || fail "foreign cursor hook lost"
jq -e '.hooks.Stop[0].hooks[0].prompt == "keep"' "$S" >/dev/null || fail "prompt-type hook lost"
[ "$(count "$S" "$claude_cmds")" = 3 ] || fail "claude kiss hooks not exactly once"
[ "$(count "$C" "$cursor_cmds")" = 2 ] || fail "cursor kiss hooks not exactly once"
jq -e '.statusLine.command | contains("cda-kiss/hooks/kiss-statusline.sh")' "$S" >/dev/null || fail "kiss statusLine not set"
[ "$(readlink "$KB")" = "$CDA_HOOK" ] || fail "kit cda-hook link not at CDA_HOOK"
jq -e --arg b "\"$KB\" kiss activate \"$K\"" '[.hooks.SessionStart[].hooks[].command] | index($b)' "$S" >/dev/null \
  || fail "claude kiss SessionStart is not the kit cda-hook"
jq -e --arg b "\"$KB\" kiss mode-tracker \"$K\"" '[.hooks.beforeSubmitPrompt[].command] | index($b)' "$C" >/dev/null \
  || fail "cursor kiss beforeSubmitPrompt is not the kit cda-hook"
# A wired hook runs with no node at all on PATH.
act="$(jq -r --arg k "$K" '[.hooks.SessionStart[].hooks[].command | select(contains($k))][0]' "$S")"
# (role / run vars from a calling orchestrator would silence it)
out="$(echo '{"source":"startup"}' | env -u CDA_ROLE -u ORCH_RUN_ID -u CDA_ROUTING -u CLAUDE_PROJECT_DIR \
  -u GROK_HOOK_EVENT -u CURSOR_VERSION KISS_MAP=0 PATH=/nonexistent "$BASH" -c "$act")"
case "$out" in *"KISS MODE ACTIVE"*) ;; *) fail "wired kiss hook does not run without PATH: $act → $out";; esac
[ "$(readlink "$CLAUDE_CONFIG_DIR/CLAUDE.md")" = "$PWD/claude/CLAUDE.md" ] || fail "CLAUDE.md not linked into CLAUDE_CONFIG_DIR"
[ ! -e "$HOME/.claude/CLAUDE.md" ] || fail "CLAUDE.md linked into \$HOME/.claude"

# uninstall: only kiss entries + kiss-owned statusLine go
inst --uninstall
[ "$(count "$S" "$claude_cmds")" = 0 ] && [ "$(count "$C" "$cursor_cmds")" = 0 ] || fail "kiss hooks left after uninstall"
jq -e '.statusLine == null and .model == "opus"' "$S" >/dev/null || fail "uninstall statusLine/model wrong"
jq -e '.hooks.SessionStart | length == 1' "$S" >/dev/null || fail "foreign claude hook removed"
jq -e '.hooks.sessionStart | length == 1' "$C" >/dev/null || fail "foreign cursor hook removed"
jq -e '.hooks.Stop | length == 1' "$S" >/dev/null || fail "prompt-type hook removed by uninstall"
[ ! -e "$CLAUDE_CONFIG_DIR/CLAUDE.md" ] && [ ! -L "$CLAUDE_CONFIG_DIR/CLAUDE.md" ] || fail "CLAUDE.md link left after uninstall"

# cdamux sub-agent ledger hooks: opt-in only, idempotent, removed by --uninstall
D="$PWD/cdamux/hooks"
dcount() { jq --arg d "$D" "[$claude_cmds | select(contains(\$d))] | length" "$S"; }
inst; [ "$(dcount)" = 0 ] || fail "cdamux hooks wired without --cdamux-hooks"
inst --cdamux-hooks; inst --cdamux-hooks
[ "$(dcount)" = 9 ] || fail "cdamux hooks not exactly once (9 incl. SessionEnd, PreToolUse)"
jq -e --arg d "$D" '[.hooks.SubagentStop[].hooks[].command | select(contains($d))] | length == 1' "$S" >/dev/null || fail "no cdamux SubagentStop hook"
[ "$(count "$S" "$claude_cmds")" = 3 ] || fail "kiss hooks changed by --cdamux-hooks"
# SessionStart: foreign + kiss + cdamux side by side; a plain re-install (kiss rewire) keeps cdamux
ss_ok() { jq -e --arg d "$D" --arg k "$K" '[.hooks.SessionStart[].hooks[].command] as $c
  | ($c | index("echo mine")) and ([$c[] | select(contains($k))] | length == 1) and ([$c[] | select(contains($d))] | length == 1)' "$S" >/dev/null; }
ss_ok || fail "claude SessionStart: kiss and cdamux not both present once"
inst; ss_ok || fail "plain install dropped the cdamux SessionStart hook"
ccount() { jq --arg d "$D" "[$cursor_cmds | select(contains(\$d))] | length" "$C"; }
[ "$(ccount)" = 12 ] || fail "cursor cdamux hooks not exactly once"
jq -e --arg d "$D" '[.hooks.subagentStop[].command | select(contains($d))] | length == 1' "$C" >/dev/null || fail "no cdamux subagentStop hook"
jq -e --arg d "$D" --arg k "$K" '[.hooks.sessionStart[].command] as $c
  | ([$c[] | select(contains($k))] | length == 1) and ([$c[] | select(contains($d))] | length == 1)' "$C" >/dev/null || fail "cursor sessionStart: kiss and cdamux not both present once"
jq -e '.hooks.sessionStart | map(.command) | index("echo mine")' "$C" >/dev/null || fail "foreign cursor hook lost by --cdamux-hooks"
OCL="$XDG_CONFIG_HOME/opencode/plugins/cdamux-subagent.js"
"$SH" ./install.sh --opencode --no-claude --no-cursor >"$tmp/out" 2>&1 || fail "opencode install"
[ ! -e "$OCL" ] || fail "opencode plugin linked without --cdamux-hooks"
"$SH" ./install.sh --opencode --no-claude --no-cursor --cdamux-hooks >"$tmp/out" 2>&1 || fail "opencode install --cdamux-hooks"
[ "$(readlink "$OCL")" = "$D/opencode-subagent.js" ] || fail "opencode plugin not linked"
inst --uninstall
"$SH" ./install.sh --opencode --no-claude --no-cursor --uninstall >"$tmp/out" 2>&1 || fail "opencode uninstall"
[ ! -L "$OCL" ] || fail "opencode plugin link left after uninstall"
[ "$(dcount)" = 0 ] && [ "$(ccount)" = 0 ] || fail "cdamux hooks left after uninstall"
jq -e '.hooks.SubagentStop == null' "$S" >/dev/null || fail "empty SubagentStop event left"
jq -e '[.hooks.SessionStart[].hooks[].command] == ["echo mine"]' "$S" >/dev/null || fail "claude SessionStart after uninstall wrong"
jq -e '.hooks.subagentStop == null and (.hooks.sessionStart | length == 1)' "$C" >/dev/null || fail "cursor cdamux uninstall wrong"

# --cursor-home without a value: clear error, not an unbound-variable crash
! "$SH" ./install.sh --cursor-home >"$tmp/out" 2>&1 || fail "--cursor-home without DIR accepted"
grep -q 'needs a DIR' "$tmp/out" || fail "no clear --cursor-home error"

# a foreign statusLine is kept on install and on uninstall
jq '.statusLine = {type:"command", command:"my-line"}' "$S" > "$tmp/s" && mv "$tmp/s" "$S"
inst;              [ "$(jq -r .statusLine.command "$S")" = my-line ] || fail "foreign statusLine clobbered"
inst --uninstall;  [ "$(jq -r .statusLine.command "$S")" = my-line ] || fail "foreign statusLine removed"

# invalid JSON: warned by name, left byte-identical
printf '{ not json\n' > "$S"; cp "$S" "$tmp/orig"
inst
grep -q "warn: $S" "$tmp/out" || fail "no warning naming $S"
cmp -s "$S" "$tmp/orig" || fail "invalid settings.json modified"
inst --uninstall
grep -q "warn: $S" "$tmp/out" || fail "no warning on uninstall"
cmp -s "$S" "$tmp/orig" || fail "invalid settings.json modified by uninstall"

# cdamux nav-bind: opt-in only, idempotent, removed by --uninstall; never clobber foreign tmux lines
FRAG="$CDA_AITOOLS_HOME/tmux-nav-bind.conf"
TMUX="$HOME/.tmux.conf"
printf '# keep-me\n' >"$TMUX"
inst; [ ! -e "$FRAG" ] || fail "nav-bind fragment without --cdamux-nav-bind"
inst --cdamux-nav-bind; inst --cdamux-nav-bind
[ "$(readlink -f "$FRAG")" = "$(readlink -f "$PWD/aitools/templates/tmux-nav-bind.conf")" ] || fail "nav-bind fragment not linked"
grep -q "bind-key -n M-n" "$FRAG" || fail "nav-bind fragment missing M-n"
grep -q '# keep-me' "$TMUX" || fail "foreign tmux.conf line lost"
grep -c 'BEGIN cda-aitools nav-bind' "$TMUX" | grep -qx 1 || fail "nav-bind markers not exactly once"
grep -q "source-file $FRAG" "$TMUX" || fail "tmux.conf missing source-file"
"$SH" ./install.sh --dry-run --no-claude --no-cursor --cdamux-nav-bind >"$tmp/out" 2>&1 || fail "dry-run --cdamux-nav-bind"
grep -q 'DRY  ' "$tmp/out" || fail "dry-run produced no DRY lines"
inst --uninstall
[ ! -e "$FRAG" ] && [ ! -L "$FRAG" ] || fail "nav-bind fragment left after uninstall"
grep -q '# keep-me' "$TMUX" || fail "foreign tmux.conf line removed by uninstall"
! grep -q 'cda-aitools nav-bind' "$TMUX" || fail "nav-bind markers left after uninstall"

# Antigravity: flattened skills + named kiss hook; --no-cursor --no-claude stay off.
G="$HOME/.gemini/config"
mkdir -p "$G"
jq -n '{reminder:{PreInvocation:[{type:"command",command:"echo mine"}]}}' > "$G/hooks.json"
"$SH" ./install.sh --antigravity --no-cursor --no-claude --no-opencode --no-agents >"$tmp/out" 2>&1 \
  || { cat "$tmp/out" >&2; fail "install.sh --antigravity"; }
[ -L "$G/skills/cda-kiss" ] || fail "antigravity skills not linked"
jq -e --arg k "$K" '.kiss.SessionStart[0].command | contains($k)' "$G/hooks.json" >/dev/null \
  || fail "antigravity kiss SessionStart missing"
jq -e --arg k "$K" '.kiss.PreInvocation[0].command | contains($k)' "$G/hooks.json" >/dev/null \
  || fail "antigravity kiss PreInvocation missing"
jq -e '.reminder.PreInvocation[0].command == "echo mine"' "$G/hooks.json" >/dev/null \
  || fail "antigravity foreign named hook lost"
"$SH" ./install.sh --antigravity --no-cursor --no-claude --no-opencode --no-agents --cdamux-hooks >"$tmp/out" 2>&1 \
  || { cat "$tmp/out" >&2; fail "install.sh --antigravity --cdamux-hooks"; }
jq -e '.cdamux.SessionStart and .kiss.SessionStart' "$G/hooks.json" >/dev/null \
  || fail "antigravity kiss+cdamux named hooks not both present"
"$SH" ./install.sh --antigravity --no-cursor --no-claude --no-opencode --no-agents --uninstall >"$tmp/out" 2>&1 \
  || { cat "$tmp/out" >&2; fail "antigravity uninstall"; }
[ ! -L "$G/skills/cda-kiss" ] || fail "antigravity skill link left after uninstall"
jq -e '.kiss == null and .cdamux == null and .reminder.PreInvocation[0].command == "echo mine"' "$G/hooks.json" >/dev/null \
  || fail "antigravity uninstall wrong"

# Grok: matcher groups under ~/.grok/hooks. Claude's copy (Grok also loads it)
# matches new|load and uses the very same command, so the two dedupe.
printf '{}\n' > "$S"
"$SH" ./install.sh --grok --claude --no-cursor --no-opencode --no-agents --no-antigravity >"$tmp/out" 2>&1 \
  || { cat "$tmp/out" >&2; fail "install.sh --grok"; }
GK="$HOME/.grok/hooks/cda-kiss.json"
[ -f "$GK" ] || fail "grok kiss hook file missing"
jq -e --arg b "\"$KB\" kiss activate \"$K\"" '.hooks.SessionStart[0].hooks[0].command == $b' "$GK" >/dev/null \
  || fail "grok kiss SessionStart missing"
jq -e '.hooks.SessionStart[0].matcher == null' "$GK" >/dev/null \
  || fail "grok SessionStart must not use Claude's matcher"
jq -e --arg k "$K" '.hooks.UserPromptSubmit[0].hooks[0].command | contains($k)' "$GK" >/dev/null \
  || fail "grok kiss UserPromptSubmit missing"
jq -e --arg b "\"$KB\" kiss grok-pretool \"$K\"" '.hooks.PreToolUse[0].hooks[0].command == $b' "$GK" >/dev/null \
  || fail "grok kiss PreToolUse missing"
jq -e '.hooks.SessionStart[-1].matcher == "startup|resume|clear|compact|new|load"' "$S" >/dev/null \
  || fail "claude SessionStart matcher missing new|load"
[ "$(jq -r '.hooks.SessionStart[-1].hooks[0].command' "$S")" = "$(jq -r '.hooks.SessionStart[0].hooks[0].command' "$GK")" ] \
  || fail "claude and grok kiss SessionStart commands differ (no dedupe)"
"$SH" ./install.sh --grok --no-cursor --no-claude --no-opencode --no-agents --no-antigravity --cdamux-hooks >"$tmp/out" 2>&1 \
  || { cat "$tmp/out" >&2; fail "install.sh --grok --cdamux-hooks"; }
GC="$HOME/.grok/hooks/cdamux.json"
jq -e '.hooks.SessionStart and .hooks.PreToolUse and .hooks.PermissionRequest == null' "$GC" >/dev/null \
  || fail "grok cdamux events wrong"
"$SH" ./install.sh --grok --no-cursor --no-claude --no-opencode --no-agents --no-antigravity --uninstall >"$tmp/out" 2>&1 \
  || { cat "$tmp/out" >&2; fail "grok uninstall"; }
jq -e '.hooks.SessionStart == null and .hooks.UserPromptSubmit == null' "$GK" >/dev/null \
  || fail "grok kiss hooks left after uninstall"
[ ! -e "$GC" ] || fail "grok cdamux hooks left after uninstall"

# `kiss-hooks wire grok` (the Nix activation): a stale cda-kiss.json (store path gone) is
# replaced, a current one is not rewritten, and cdamux.json is never touched.
KH=skills/quality/cda-kiss/hooks/kiss-hooks
mkdir -p "$HOME/.grok/hooks"
stale='"/nix/store/gone-cda-kiss/cda-hook" kiss activate "/nix/store/gone-cda-kiss/SKILL.md"'
jq -n --arg c "$stale" '{hooks:{SessionStart:[{hooks:[{type:"command",command:$c}]}]}}' > "$GK"
printf '{"hooks":{"x":[]}}\n' > "$GC"; gc_before="$(cat "$GC")"
CDA_HOOK="$CDA_HOOK" "$SH" "$KH" wire grok >"$tmp/out" 2>&1 || { cat "$tmp/out" >&2; fail "kiss-hooks wire grok"; }
! grep -q "gone-cda-kiss" "$GK" || fail "stale grok kiss hook kept"
jq -e '(.hooks.SessionStart | length) == 1 and (.hooks.PreToolUse | length) == 1' "$GK" >/dev/null \
  || fail "grok kiss hooks not rewritten exactly once"
touch -t 200101010000 "$GK" "$tmp/gk-ref"
CDA_HOOK="$CDA_HOOK" "$SH" "$KH" wire grok >"$tmp/out" 2>&1 || fail "kiss-hooks wire grok (2nd)"
[ -z "$(find "$GK" -newer "$tmp/gk-ref")" ] || fail "current grok kiss hook file rewritten"
[ "$(cat "$GC")" = "$gc_before" ] || fail "grok cdamux.json touched"

# Where cda-hook comes from (PLAN-536 Q2a): PATH, else a cargo build into the kit state dir,
# else one warning and no kiss hook. A sandbox PATH holds only the tools install.sh needs.
BOX="$tmp/box"; mkdir -p "$BOX"
for t in bash dirname basename readlink mkdir rm mv ln date find sort sed awk mktemp cat chmod tr grep cmp; do
  p="$(command -v "$t")" || fail "no $t"; ln -s "$p" "$BOX/$t"
done
ln -s "$(command -v jq)" "$BOX/jq"; BASH_BIN="$(command -v bash)"
q() { # q <name> <extra PATH dir>: fresh config, install every kiss target, no CDA_HOOK
  local d="$tmp/q-$1"
  mkdir -p "$d/home" "$d/claude" "$d/cursor" "$d/xdg/opencode" "$d/home/.grok" "$d/home/.gemini"
  env -u CDA_HOOK HOME="$d/home" CLAUDE_CONFIG_DIR="$d/claude" CURSOR_HOME="$d/cursor" XDG_CONFIG_HOME="$d/xdg" \
    XDG_STATE_HOME="$d/state" CDA_AITOOLS_HOME="$d/aitools" PATH="$2:$tmp/nodeshim:$BOX" \
    "$BASH_BIN" ./install.sh --claude --cursor --opencode --antigravity --grok >"$d/out" 2>&1 \
    || { cat "$d/out" >&2; fail "install.sh ($1)"; }
}
kiss_n() { jq --arg k "$K" '[.. | .command? // empty | strings | select(contains($k))] | length' "$1"; }
# PATH: an older cda-hook (no `kiss`) is skipped, the next good one is linked.
mkdir -p "$tmp/old" "$tmp/onpath"
printf '#!/bin/sh\nexit 2\n' > "$tmp/old/cda-hook"; chmod +x "$tmp/old/cda-hook"
ln -s "$CDA_HOOK" "$tmp/onpath/cda-hook"
q path "$tmp/old"
grep -q "skip $tmp/old/cda-hook" "$tmp/q-path/out" || fail "older cda-hook not skipped"
q path "$tmp/onpath"
[ "$(readlink "$tmp/q-path/state/cda/bin/cda-hook")" = "$tmp/onpath/cda-hook" ] || fail "PATH cda-hook not linked"
[ "$(kiss_n "$tmp/q-path/claude/settings.json")" = 3 ] || fail "PATH: claude kiss hooks not wired"
[ -L "$tmp/q-path/xdg/opencode/plugin/kiss.mjs" ] || fail "PATH: opencode plugin not linked"
# build: no cda-hook on PATH; a stand-in cargo "builds" it where install.sh asks.
mkdir -p "$tmp/cargo"
cat > "$tmp/cargo/cargo" <<EOF
#!$BASH_BIN
while [ \$# -gt 0 ]; do [ "\$1" = --target-dir ] && t="\$2"; shift; done
mkdir -p "\$t/release" && ln -sf "$CDA_HOOK" "\$t/release/cda-hook"
EOF
chmod +x "$tmp/cargo/cargo"
q build "$tmp/cargo"
[ "$(readlink "$tmp/q-build/state/cda/bin/cda-hook")" = "$tmp/q-build/state/cda/target/release/cda-hook" ] \
  || fail "built cda-hook not linked"
for f in claude/settings.json cursor/hooks.json home/.grok/hooks/cda-kiss.json home/.gemini/config/hooks.json; do
  [ "$(kiss_n "$tmp/q-build/$f")" -gt 0 ] || fail "build: $f not wired"
done
# none: exit 0, exactly one warning, no kiss entry left — node-era ones (their files are
# gone) are stripped, foreign ones kept.
N="$tmp/q-none" OLDK='node "/kit/skills/quality/cda-kiss/hooks/activate.js"'
mkdir -p "$N/claude" "$N/cursor" "$N/home/.grok/hooks" "$N/home/.gemini/config"
jq -n --arg o "sh \"/kit/hooks/with-node.sh\" \"/kit/skills/quality/cda-kiss/hooks/activate.js\"" \
  '{hooks:{SessionStart:[{hooks:[{type:"command",command:$o}]},{hooks:[{type:"command",command:"echo mine"}]}]}}' \
  > "$N/claude/settings.json"
cp "$N/claude/settings.json" "$N/home/.grok/hooks/cda-kiss.json"
jq -n --arg o "$OLDK" '{version:1,hooks:{sessionStart:[{command:$o},{command:"echo mine"}]}}' > "$N/cursor/hooks.json"
jq -n --arg o "$OLDK" '{kiss:{SessionStart:[{type:"command",command:$o}]},mine:{SessionStart:[{type:"command",command:"echo mine"}]}}' \
  > "$N/home/.gemini/config/hooks.json"
q none "$tmp/old"
[ "$(grep -c '^warn:' "$N/out")" = 1 ] || { cat "$N/out" >&2; fail "none: not exactly one warning"; }
for f in claude/settings.json cursor/hooks.json home/.grok/hooks/cda-kiss.json home/.gemini/config/hooks.json; do
  jq -e '[.. | .command? // empty | strings] as $c | ($c | index("echo mine")) and ([$c[] | select(contains("cda-kiss/"))] == [])' \
    "$N/$f" >/dev/null || fail "none: $f still has kiss entries or lost a foreign one"
done
[ ! -e "$tmp/q-none/xdg/opencode/plugin/kiss.mjs" ] || fail "none: opencode plugin linked"

# No config written by any run names node or the old wrapper; nothing ran node.
! grep -rl -e '"node' -e 'node "' -e 'with-node' "$tmp" --include='*.json' >/dev/null || fail "a config still names node"
[ ! -e "$tmp/node-ran" ] || fail "node ran"

echo "ok: install.sh hook wiring"
