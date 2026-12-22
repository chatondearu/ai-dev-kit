#!/usr/bin/env bash
# install.sh links exactly the skills under skills/, the set skills/README.md lists, and
# nothing kept still references a skill of archive/skills/ (#763). Temp config dirs only.
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT="$PWD"

tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"' EXIT
export HOME="$tmp/home" CLAUDE_CONFIG_DIR="$tmp/claude" CURSOR_HOME="$tmp/cursor" \
  XDG_CONFIG_HOME="$tmp/xdg" XDG_STATE_HOME="$tmp/state" GEMINI_HOME="$tmp/gemini" \
  GROK_HOME="$tmp/grok" AGENTS_HOME="$tmp/agents" CODEX_HOME="$tmp/codex" \
  CDA_AITOOLS_HOME="$tmp/xdg/cda-aitools" TMUX_CONF="$tmp/tmux.conf"
mkdir -p "$HOME" "$CURSOR_HOME/skills"

fail() { echo "FAIL: $*" >&2; exit 1; }
inst() { bash ./install.sh --cursor --no-claude --no-hooks "$@" >"$tmp/out" 2>&1 || { cat "$tmp/out" >&2; fail "install.sh $*"; }; }

# Links of an archived kit skill, of another tool, and a dangling one of the user's own.
mkdir -p "$tmp/other"
ln -s "$ROOT/skills/quality/gone-skill" "$CURSOR_HOME/skills/gone-skill"
ln -s "$tmp/other" "$CURSOR_HOME/skills/foreign"
ln -s "$tmp/missing" "$CURSOR_HOME/skills/foreign-dangling"

inst --dry-run
[ -L "$CURSOR_HOME/skills/gone-skill" ] || fail "--dry-run removed a link"
inst
[ ! -L "$CURSOR_HOME/skills/gone-skill" ] || fail "stale kit link kept"
for l in foreign foreign-dangling; do
  [ -L "$CURSOR_HOME/skills/$l" ] || fail "removed $l, which is not ours"
  rm "$CURSOR_HOME/skills/$l"
done

find skills -name SKILL.md -type f | while read -r f; do basename "$(dirname "$f")"; done | sort >"$tmp/kept"
for l in "$CURSOR_HOME"/skills/*; do
  [ -f "$l/SKILL.md" ] || fail "$l does not lead to a skill"
  basename "$l"
done | sort >"$tmp/linked"
diff "$tmp/kept" "$tmp/linked" >&2 || fail "linked skills differ from skills/"
grep '^| \*\*' skills/README.md | grep -oE '`[a-z0-9-]+`' | tr -d '`' | sort >"$tmp/listed"
diff "$tmp/kept" "$tmp/listed" >&2 || fail "the skills/README.md table differs from skills/"

for d in archive/skills/*/; do
  name="$(basename "$d")"
  if grep -rnE "(^|[^a-z0-9-])$name([^a-z0-9-]|\$)" skills rules agents claude cursor doc docs README.md \
    AGENTS.md install.sh scripts aitools nix cdamux/prompts cdamux/docs cdamux/hooks cdamux/crates/*/src >&2; then
    fail "archived skill $name is still referenced"
  fi
done
echo "ok install skills"
