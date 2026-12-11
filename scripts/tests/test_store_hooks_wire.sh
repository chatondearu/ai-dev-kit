#!/usr/bin/env bash
# Nix store-path wiring (plans/PLAN-kit-single-source-nix-hooks.md): a Claude settings file
# full of kit checkout paths, wired by the packaged cdamux-hooks + kiss-hooks (fake store
# layout), keeps only store paths plus the foreign hook. Temp config dirs only.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"

tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"' EXIT
export HOME="$tmp/home" CLAUDE_CONFIG_DIR="$tmp/claude" CURSOR_HOME="$tmp/cursor" \
  XDG_CONFIG_HOME="$tmp/xdg" XDG_DATA_HOME="$tmp/data" CDA_AITOOLS_HOME="$tmp/xdg/cda-aitools" \
  CODEX_HOME="$tmp/codex" GROK_HOME="$tmp/grok" GEMINI_HOME="$tmp/gemini" AGENTS_HOME="$tmp/agents"
mkdir -p "$HOME" "$CLAUDE_CONFIG_DIR" "$CURSOR_HOME"
S="$CLAUDE_CONFIG_DIR/settings.json"
fail() { echo "FAIL: $*" >&2; exit 1; }
NODE="$(command -v node)" || fail "node not found"
# The cdamux hooks binary (PRD-533): CDA_HOOK (verify.sh builds it), else a workspace build.
CH="${CDA_HOOK:-}"
if [ -z "$CH" ]; then
  (cd "$ROOT/cdamux" && cargo build -q -p cda-hook) || fail "cannot build cda-hook"
  CH="$(cd "$ROOT/cdamux" && cd "${CARGO_TARGET_DIR:-target}" && pwd -P)/debug/cda-hook"
  export CDA_HOOK="$CH"   # install.sh --force wires the checkout set with it
fi

# fake store: the cdamux layout (wiring script with PACKAGED=1, opencode plugin, cda-hook
# link) and the kiss one (hooks + wiring script + node link)
CPKG="$tmp/nix/store/aaa-cdamux/share/cdamux/hooks"
KPKG="$tmp/nix/store/bbb-cda-kiss-hooks/share/cda-kiss"
mkdir -p "$CPKG" "$KPKG/hooks"
cp "$ROOT/cdamux/hooks/opencode-subagent.js" "$CPKG/"
sed 's/^PACKAGED=0$/PACKAGED=1/' "$ROOT/cdamux/hooks/cdamux-hooks" > "$CPKG/cdamux-hooks"
ln -s "$CH" "$CPKG/cda-hook"
cp "$ROOT/skills/quality/cda-kiss/SKILL.md" "$KPKG/"
cp "$ROOT"/skills/quality/cda-kiss/hooks/*.js "$ROOT/skills/quality/cda-kiss/hooks/kiss-statusline.sh" \
  "$ROOT/skills/quality/cda-kiss/hooks/kiss-hooks" "$KPKG/hooks/"
ln -s "$NODE" "$KPKG/hooks/node"

# settings full of checkout paths (kiss, cdamux, the old stable link) + a foreign hook
# (node-era cdamux entries: rewired to cda-hook)
K="/kit/skills/quality/cda-kiss/hooks" D="/kit/cdamux/hooks" L="/home/me/.local/share/cdamux/hooks"
jq -n --arg k "sh \"/kit/hooks/with-node.sh\" \"$K/activate.js\"" --arg d "sh \"/kit/hooks/with-node.sh\" \"$D/status.js\"" \
  --arg l "\"$L/node\" \"$L/claude-subagent.js\"" --arg sl "bash \"$K/kiss-statusline.sh\"" '{model:"opus",
  statusLine:{type:"command", command:$sl},
  hooks:{
    SessionStart:[{hooks:[{type:"command",command:"echo mine"}]},{hooks:[{type:"command",command:$k}]}],
    SubagentStart:[{hooks:[{type:"command",command:$l}]}],
    Stop:[{hooks:[{type:"command",command:$d}]},{hooks:[{type:"prompt",prompt:"keep"}]}]}}' > "$S"

wire() {
  bash "$CPKG/cdamux-hooks" wire claude >"$tmp/out" 2>&1 || { cat "$tmp/out" >&2; fail "cdamux-hooks wire"; }
  bash "$KPKG/hooks/kiss-hooks" wire >"$tmp/out" 2>&1 || { cat "$tmp/out" >&2; fail "kiss-hooks wire"; }
}
wire; cp "$S" "$tmp/s1"
wire; cmp -s "$S" "$tmp/s1" || fail "second wire is not a no-op"

# the plan's proof: only the foreign hook is off the store
off="$(jq -r '(.. | .command? // empty)' "$S" | grep -v /nix/store/ || true)"
[ "$off" = "echo mine" ] || fail "commands off the store: $off"
jq -e '.model == "opus" and (.hooks.Stop | map(.hooks[0].prompt) | index("keep"))' "$S" >/dev/null || fail "other settings lost"
n() { jq --arg m "$1" '[.. | .command? // empty | strings | select(contains($m))] | length' "$S"; }
[ "$(n "$KPKG/hooks/")" = 4 ] || fail "expected 3 kiss hooks + status line from the store"
[ "$(n "$CPKG/")" = 9 ] || fail "expected 9 cdamux hooks from the store"

# the store kiss hook runs (lib.js reads ../SKILL.md) with the packaged node only
act="$(jq -r '.hooks.SessionStart[-1].hooks[0].command' "$S")"
# (role / run vars from a calling orchestrator would silence it)
out="$(printf '{"hook_event_name":"SessionStart","source":"startup"}' | env -u CDA_ROLE -u ORCH_RUN_ID \
  -u CDA_ROUTING -u CLAUDE_PROJECT_DIR -u GROK_HOOK_EVENT -u CURSOR_VERSION KISS_MAP=0 PATH=/usr/bin:/bin sh -c "$act")" \
  || fail "store kiss hook failed"
case "$out" in *"## The smallest complete change"*) ;; *) fail "store kiss hook did not read SKILL.md: $out";; esac

# a foreign status line is kept
jq '.statusLine.command = "my-line"' "$S" > "$tmp/s" && mv "$tmp/s" "$S"
wire; [ "$(jq -r .statusLine.command "$S")" = my-line ] || fail "foreign statusLine clobbered"

# install.sh leaves store-managed Claude hooks alone, unless --force
cp "$S" "$tmp/s2"
bash "$ROOT/install.sh" --claude --no-cursor --no-opencode --cdamux-hooks >"$tmp/out" 2>&1 \
  || { cat "$tmp/out" >&2; fail "install.sh"; }
grep -q 'come from the Nix store' "$tmp/out" || fail "install.sh did not warn"
cmp -s "$S" "$tmp/s2" || fail "install.sh rewired store-managed Claude hooks"
bash "$ROOT/install.sh" --claude --no-cursor --no-opencode --cdamux-hooks --force >"$tmp/out" 2>&1 \
  || { cat "$tmp/out" >&2; fail "install.sh --force"; }
[ "$(n /nix/store/)" = 0 ] || fail "install.sh --force left store hooks"
[ "$(n "$ROOT/skills/quality/cda-kiss/hooks/")" = 3 ] || fail "install.sh --force did not wire checkout kiss hooks"

# only the cdamux set from the store: install.sh skips it and still wires the kiss set
bash "$CPKG/cdamux-hooks" wire claude >/dev/null
jq '.hooks.SessionStart |= map(select(any(.hooks[]?; (.command? // "") | contains("cda-kiss/hooks")) | not))' "$S" > "$tmp/s" && mv "$tmp/s" "$S"
bash "$ROOT/install.sh" --claude --no-cursor --no-opencode --cdamux-hooks >"$tmp/out" 2>&1 \
  || { cat "$tmp/out" >&2; fail "install.sh (cdamux from store)"; }
[ "$(n "$CPKG/")" = 9 ] || fail "install.sh rewired store-managed cdamux hooks"
[ "$(n "$ROOT/skills/quality/cda-kiss/hooks/")" = 3 ] || fail "install.sh skipped kiss hooks not managed by Nix"
[ ! -e "$CODEX_HOME" ] && [ ! -e "$GROK_HOME" ] || fail "test wrote outside its Claude config"

echo "ok: store-path hook wiring"
