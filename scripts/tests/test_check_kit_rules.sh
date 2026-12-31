#!/usr/bin/env bash
# check-kit-rules.mjs passes on a clean fixture and fails on each planted contradiction.
set -euo pipefail
cd "$(dirname "$0")/../.."
ROOT="$PWD"
tmp="$(mktemp -d)"; trap 'rm -rf "$tmp"' EXIT
fail() { echo "FAIL: $*" >&2; exit 1; }

repo="$tmp/repo"
mkdir -p "$repo"
git -C "$repo" init -q

run() { git -C "$repo" add -A; node "$ROOT/scripts/check-kit-rules.mjs" "$repo" >"$tmp/out" 2>&1; }

# plant <file> <text> <message>: the check fails on it, names the file, then it is removed.
plant() {
  mkdir -p "$(dirname "$repo/$1")"
  printf '%b\n' "$2" >"$repo/$1"
  ! run || fail "passed with: $2"
  grep -qF "$1:" "$tmp/out" && grep -qF "$3" "$tmp/out" || { cat "$tmp/out" >&2; fail "no '$3' for $1"; }
  rm "$repo/$1"
}

# The allowed forms next to each refused one.
mkdir -p "$repo"/skills/core/demo/prompts
cat >"$repo/skills/README.md" <<'EOF'
Linked as `~/.cursor/skills/<name>/`.
EOF
cat >"$repo/skills/core/demo/SKILL.md" <<'EOF'
A second `changes_requested` blocks. A missing verdict is `error`.
Commit with `git commit -F <file>`. Run `bash <skills>/demo/run.sh`; `cargo test` detects.
EOF
echo '{"allow": ["Bash(git rebase *)", "Bash(git merge-base *)"]}' >"$repo/skills/core/demo/worker-settings.json"
run || { cat "$tmp/out" >&2; fail "clean fixture"; }

p=skills/core/demo/planted.md
plant "$p" 'missing = changes_requested;' 'missing review verdict'
plant "$p" 'No verdict file\nmeans `changes_requested`' 'missing review verdict'
plant "$p" "git commit -m \"\$(cat <<'EOF'" 'not a heredoc'
plant "$p" "git commit -F - <<EOF" 'not a heredoc'
plant "$p" 'SKILL=~/.cursor/skills/demo' 'several agents'
plant skills/core/demo/prompts/reviewer.md 'tests as `cargo test`' 'own test command'
plant cdamux/crates/cdamux-core/src/preamble.rs 'run cargo test' 'own test command'
plant "$p" 'Fix them; re-review until clean or BLOCKED' 'its own diff once'
plant cdamux/prompts/worker-preamble.md 'Review\nuntil clean.' 'its own diff once'
plant skills/quality/cda-retro/SKILL.md 'Call the Skill tool with x.' 'sandboxed worker'
plant skills/quality/cda-retro/SKILL.md 'searching through session logs' 'sandboxed worker'
for f in cdamux/config/worker-settings.json skills/core/cda-dev/templates/worker-settings.json; do
  plant "$f" '"Bash(git merge origin/__DEFAULT__)"' 'never a merge'
  plant "$f" '"Bash(git pull *)"' 'never a merge'
done

echo "ok check kit rules"
