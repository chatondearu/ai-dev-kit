#!/usr/bin/env bash
# kiss hooks — `cda-hook kiss …` on the real SKILL.md (no host config touched). Byte-level
# parity with the node hooks they replaced: cdamux/crates/cda-hook/tests/kiss_golden.rs.
set -euo pipefail
cd "$(dirname "$0")"
SKILL="$(cd .. && pwd)/SKILL.md"

tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"' EXIT
export CLAUDE_CONFIG_DIR="$tmp"          # keep state writes out of the real config
unset CLAUDE_PROJECT_DIR CURSOR_VERSION ORCH_RUN_ID CDA_ROUTING CDA_ROLE CDA_GRAPHIFY GROK_HOOK_EVENT GROK_SESSION_ID 2>/dev/null || true
fail() { echo "FAIL: $*" >&2; exit 1; }

# The binary: CDA_HOOK (verify.sh builds it), else a workspace build.
H="${CDA_HOOK:-}"
if [ -z "$H" ]; then
  (cd ../../../../cdamux && cargo build -q -p cda-hook) || fail "cannot build cda-hook"
  H="$(cd ../../../../cdamux && cd "${CARGO_TARGET_DIR:-target}" && pwd -P)/debug/cda-hook"
fi
# A `node` that leaves a mark: the hooks must never run it.
mkdir -p "$tmp/bin"; printf '#!/bin/sh\ntouch "%s/node-ran"\nexit 1\n' "$tmp" > "$tmp/bin/node"; chmod +x "$tmp/bin/node"
export PATH="$tmp/bin:$PATH"
k() { "$H" kiss "$1" "$SKILL"; }   # k <hook>, payload on stdin

# Levels table: only the active row survives; the rules are SKILL.md's.
out="$(echo '{"prompt":"/kiss lite"}' | k mode-tracker)"
case "$out" in "KISS MODE ACTIVE — level: lite"*) ;; *) fail "mode-tracker /kiss lite header: $out";; esac
echo "$out" | grep -q '\*\*lite\*\*' && ! echo "$out" | grep -q '\*\*ultra\*\*' || fail "lite keeps only its row"
echo "$out" | grep -q "Smallest complete change" || fail "rules not read from SKILL.md"
echo "$out" | grep -q "lazy senior developer" && fail "text after the kiss:more marker injected"
[ "$(cat "$tmp/.kiss-active")" = lite ] || fail "/kiss lite did not persist"

# sticky off round trip: off -> fresh SessionStart is silent -> /kiss re-enables
export CLAUDE_PROJECT_DIR="$tmp/proj"
echo '{"prompt":"stop kiss"}' | k mode-tracker >/dev/null
out="$(echo '{"source":"startup"}' | KISS_MAP=0 k activate)"
echo "$out" | grep -q "KISS MODE ACTIVE" && fail "activate kept the ruleset after off"
echo "$out" | grep -q "CDA ROUTING" || fail "routing dropped with kiss off"
echo '{"prompt":"/kiss"}' | k mode-tracker >/dev/null
echo '{"source":"startup"}' | KISS_MAP=0 k activate | grep -q "KISS MODE ACTIVE — level: full" || fail "/kiss did not re-enable"
echo "kiss hooks: sticky off round trip passed"

# Routing: on by default, silent inside orch.sh runs and with CDA_ROUTING=0,
# orchestrator block when CDA_ROLE=orchestrator, carried in Cursor's additional_context
out="$(echo '{"source":"startup"}' | KISS_MAP=0 k activate)"
echo "$out" | grep -q '`cda-dev`' || fail "routing does not name cda-dev"
echo "$out" | grep -q "cdamux orchestrator" && fail "default routing is orchestrator block"
out="$(echo '{"source":"startup"}' | CDA_ROLE=orchestrator KISS_MAP=0 k activate)"
echo "$out" | grep -q '`cda-orchestrator`' || fail "orch routing does not name cda-orchestrator"
echo "$out" | grep -q "AskQuestion" || fail "orch routing missing AskQuestion ban"
echo "$out" | grep -q -e '`cda-dev`' -e "KISS MODE ACTIVE" && fail "orch routing has lane text or KISS"
for v in ORCH_RUN_ID=run1 CDA_ROUTING=0; do
  out="$(echo '{"source":"startup"}' | env "$v" KISS_MAP=0 "$H" kiss activate "$SKILL")"
  echo "$out" | grep -q "CDA ROUTING" && fail "routing injected with $v"
  echo "$out" | grep -q "KISS MODE ACTIVE" || fail "ruleset lost with $v"
done
# Per-directory opt-out: <config dir>/cda-routing-off lists path prefixes; KISS stays on.
mkdir -p "$tmp/owned/repo/sub" "$tmp/owned-not"
printf '# another workflow routes here\n%s\n' "$tmp/owned" > "$tmp/cda-routing-off"
out="$(echo '{"source":"startup"}' | CLAUDE_PROJECT_DIR="$tmp/owned/repo/sub" KISS_MAP=0 k activate)"
echo "$out" | grep -q "CDA ROUTING" && fail "routing injected under a listed dir"
echo "$out" | grep -q "KISS MODE ACTIVE" || fail "ruleset lost under a listed dir"
echo '{"source":"startup"}' | CLAUDE_PROJECT_DIR="$tmp/owned-not" KISS_MAP=0 k activate | grep -q "CDA ROUTING" \
  || fail "routing missing outside listed dirs"
out="$(cd "$tmp/owned/repo" && echo '{"source":"startup"}' | env -u CLAUDE_PROJECT_DIR KISS_MAP=0 "$H" kiss activate "$SKILL")"
echo "$out" | grep -q "CDA ROUTING" && fail "cwd fallback ignored the opt-out list"
rm "$tmp/cda-routing-off"
echo '{"source":"startup"}' | HOME="$tmp" CURSOR_VERSION=1 KISS_MAP=0 k activate \
  | jq -e '.additional_context | contains("CDA ROUTING")' >/dev/null || fail "cursor additional_context lacks routing"
echo '{"source":"startup"}' | HOME="$tmp" CURSOR_VERSION=1 CDA_ROLE=orchestrator KISS_MAP=0 k activate \
  | jq -e '.additional_context | contains("cdamux orchestrator") and (contains("KISS MODE ACTIVE") | not)' >/dev/null \
  || fail "cursor additional_context lacks orch routing or still has KISS"
grok() { printf '%s' "{\"session_id\":\"$1\"}" | HOME="$tmp" GROK_HOOK_EVENT=pre_tool_use GROK_SESSION_ID="$1" KISS_MAP=0 k grok-pretool; }
grok s1 | jq -e '.hookSpecificOutput.additionalContext | contains("KISS MODE ACTIVE") and contains("CDA ROUTING")' >/dev/null \
  || fail "grok PreToolUse missing KISS"
[ -z "$(grok s1)" ] || fail "grok PreToolUse injected twice for one session"
grok s2 | jq -e '.hookSpecificOutput.additionalContext | contains("KISS MODE ACTIVE")' >/dev/null || fail "grok PreToolUse missing on a second session"
echo '{"source":"new","hook_event_name":"SessionStart"}' | HOME="$tmp" GROK_HOOK_EVENT=session_start KISS_MAP=0 k activate \
  | jq -e '.systemMessage | contains("KISS MODE ACTIVE") and contains("CDA ROUTING")' >/dev/null \
  || fail "grok SessionStart systemMessage missing KISS/routing"
echo '{"hookEventName":"SessionStart","conversationId":"u"}' | HOME="$tmp" KISS_MAP=0 k activate \
  | jq -e '.injectSteps[0].systemMessage.systemMessage | contains("KISS MODE ACTIVE") and contains("CDA ROUTING")' >/dev/null \
  || fail "antigravity injectSteps missing KISS/routing"
echo '{"hookEventName":"PreInvocation","lastUserInput":"/kiss lite"}' | HOME="$tmp" k mode-tracker \
  | jq -e '.injectSteps[0].systemMessage.systemMessage | contains("level: lite")' >/dev/null \
  || fail "antigravity PreInvocation /kiss lite injectSteps"
echo "kiss hooks: routing cases passed"

# Graphify: on + graph injects the pointer instead of the repo map (cwd = fixture repo)
grepo="$tmp/graph-repo"
mkdir -p "$grepo/graphify-out" "$grepo/src"
printf '{}\n' > "$grepo/graphify-out/graph.json"; printf 'x\n' > "$grepo/src/a.js"
git -C "$grepo" init -q; git -C "$grepo" add .
act() { (cd "$grepo" && echo '{"source":"startup"}' | "$@" "$H" kiss activate "$SKILL"); }
out="$(act env CDA_GRAPHIFY=1)"
echo "$out" | grep -q "GRAPH_REPORT.md" && ! echo "$out" | grep -q "Repo map" || fail "on+graph: pointer, no repo map"
out="$(act env -u CDA_GRAPHIFY KISS_MAP=1)"
echo "$out" | grep -q "Repo map" && ! echo "$out" | grep -q "GRAPH_REPORT.md" || fail "off + KISS_MAP=1: repo map, no pointer"
# #676: SessionStart stays under 1 KB by default (no repo map).
out="$(act env -u CDA_GRAPHIFY -u KISS_MAP)"
echo "$out" | grep -q "Repo map" && fail "repo map injected without KISS_MAP=1"
bytes="$(printf '%s' "$out" | wc -c | tr -d ' ')"
[ "$bytes" -le 1024 ] || fail "SessionStart output is $bytes bytes, over 1024"
rm "$grepo/graphify-out/graph.json"
out="$(act env CDA_GRAPHIFY=1 KISS_MAP=1)"
echo "$out" | grep -q "Repo map" && ! echo "$out" | grep -q "GRAPH_REPORT.md" || fail "on+no-graph: repo map, no pointer"
echo "kiss hooks: graphify SessionStart cases passed"

# Orchestrator: /kiss never injects or switches KISS (mode-tracker, Cursor, opencode).
echo '{"prompt":"/kiss ultra"}' | k mode-tracker >/dev/null
out="$(echo '{"prompt":"/kiss lite"}' | CDA_ROLE=orchestrator k mode-tracker)"
[ -z "$out" ] || fail "orchestrator /kiss injected: $out"
[ "$(cat "$tmp/.kiss-active")" = ultra ] || fail "orchestrator /kiss switched the level"
out="$(echo '{"prompt":"/kiss lite"}' | HOME="$tmp" CURSOR_VERSION=1 CDA_ROLE=orchestrator k mode-tracker)"
[ "$out" = '{}' ] || fail "cursor orchestrator /kiss output: $out"
[ ! -e "$tmp/node-ran" ] || fail "a kiss hook ran node"
echo "kiss hooks: orchestrator cases passed"

# opencode plugin (opencode runs it; node stands in here): thin wrapper over cda-hook.
NODE="$(PATH="${PATH#"$tmp/bin:"}"; command -v node || true)"
if [ -z "$NODE" ]; then echo "kiss hooks: opencode plugin skipped (no node)"; exit 0; fi
MJS="$(cd ../opencode && pwd)/kiss.mjs"
oc() { XDG_CONFIG_HOME="$tmp/xdg" XDG_STATE_HOME="$tmp/state" CDA_HOOK="$H" "$NODE" --input-type=module -e "$1" "$MJS" "${2:-}"; }
system='const { default: p } = await import(process.argv[1]); const out = { system: [] };
await (await p.server())["experimental.chat.system.transform"]({}, out); console.log(out.system.join("\n"));'
mode='const { default: p } = await import(process.argv[1]);
await (await p.server())["command.execute.before"]({ command: "kiss", arguments: process.argv[2] });'
out="$(CDA_ROLE=orchestrator oc "$system")"
echo "$out" | grep -q "cdamux orchestrator" || fail "opencode orchestrator lacks orch routing"
echo "$out" | grep -q "KISS MODE ACTIVE" && fail "opencode orchestrator injected KISS"
oc "$system" | grep -q "KISS MODE ACTIVE — level: full" || fail "opencode default lost KISS"
CDA_ROLE=orchestrator oc "$mode" lite
[ -e "$tmp/xdg/opencode/.kiss-active" ] && fail "opencode orchestrator /kiss wrote the flag"
oc "$mode" lite
[ "$(cat "$tmp/xdg/opencode/.kiss-active")" = lite ] || fail "opencode /kiss lite did not persist"
oc "$system" | grep -q "level: lite" || fail "opencode system text ignores the level"
echo "kiss hooks: opencode plugin cases passed"
