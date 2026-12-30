#!/usr/bin/env bash
# cda-onboard audit: proposals, the three config write paths, the state file.
# Everything runs under a temp HOME. CDAMUX_BIN: a cdamux with `config check`.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd -P)"
AUDIT="$ROOT/skills/core/cda-onboard/scripts/audit.sh"
if [ -z "${CDAMUX_BIN:-}" ]; then
  (cd "$ROOT/cdamux" && cargo build -q -p cdamux-cli)
  CDAMUX_BIN="$(cd "$ROOT/cdamux" && cd "${CARGO_TARGET_DIR:-target}" && pwd -P)/debug/cdamux"
fi
export CDAMUX_BIN

T="$(mktemp -d)"
trap 'rm -rf "$T"' EXIT
T="$(cd -P "$T" && pwd -P)"
unset CDAMUX_AGENT_ID CDAMUX_CONFIG CLAUDE_CONFIG_DIR CURSOR_HOME GEMINI_HOME CODEX_HOME
export HOME="$T/home" XDG_CONFIG_HOME="$T/home/.config" CDAMUX_HOME="$T/state" CDA_ONBOARD_DOCTOR=''
CFG="$XDG_CONFIG_HOME/cdamux/config.toml"
P="$T/home/dev/app"
mkdir -p "$P" "$(dirname "$CFG")"
git -C "$P" init -q
# The shape of fluffmind's manifest.
cat >"$P/package.json" <<'EOF'
{
  "packageManager": "pnpm@11.9.0",
  "scripts": { "build": "turbo run build", "test:parity": "playwright test", "test:parity:install": "x", "env:set": "x" },
  "devDependencies": { "@playwright/test": "1.56.1" }
}
EOF

fail() { printf 'FAIL: %s\n' "$1" >&2; printf '%s\n' "${OUT:-}" >&2; exit 1; }
has() { case "$OUT" in *"$1"*) ;; *) fail "output lacks: $1" ;; esac; }
hasnt() { case "$OUT" in *"$1"*) fail "output holds: $1" ;; esac; }
audit() { OUT="$(bash "$AUDIT" "$@" "$P" 2>&1)" || fail "audit exit $?"; }

printf '# keep me\nschema_version = 1\n\n[agents]\ndefault = "claude" # mine' >"$CFG"
cp "$CFG" "$T/orig.toml"

# Agent session: proposes, writes nothing to the config, even with --apply.
CDAMUX_AGENT_ID=c-x audit --apply
has 'CDAMUX_AGENT_ID is set'
has 'allow = ["pnpm install", "pnpm build", "pnpm run test:parity", "pnpm exec playwright"]'
cmp -s "$CFG" "$T/orig.toml" || fail 'agent session changed the config'
for bad in '"pnpm"' '"pnpm exec"' '"npx"' '"bash"' 'test:parity:install' 'env:set'; do hasnt "$bad"; done

# Without --apply: diff only.
audit
has '+allow = ["pnpm install"'
cmp -s "$CFG" "$T/orig.toml" || fail 'config changed without --apply'

# --apply: appended, existing bytes kept, second run changes nothing.
audit --apply
head -c "$(wc -c <"$T/orig.toml")" "$CFG" | cmp -s - "$T/orig.toml" || fail 'existing text rewritten'
grep -qF "[worker.projects.\"$P\"]" "$CFG" || fail 'no worker block'
grep -qF "path = \"$T/home/dev\"" "$CFG" || fail 'no root'
"$CDAMUX_BIN" config check >/dev/null || fail 'written config refused'
cp "$CFG" "$T/applied.toml"
cp "$P/.cda/onboard.json" "$T/state.json"
audit --apply
hasnt 'cdamux config changes'
cmp -s "$CFG" "$T/applied.toml" || fail 'second run changed the config'
cmp -s "$P/.cda/onboard.json" "$T/state.json" || fail 'second run changed the state file'
for field in '"schema": 1' '"kit_rev": "' '"cdamux_version": "' '"modules": []' '"audited_at": "'; do
  grep -qF "$field" "$P/.cda/onboard.json" || fail "state file lacks $field"
done

# A new command once the table exists cannot be appended: printed, file untouched.
printf 'test:\n\ttrue\n' >"$P/Makefile"
audit --apply
has 'merge it by hand'
cmp -s "$CFG" "$T/applied.toml" || fail 'unparsable append was written'
rm "$P/Makefile"

# Nix-managed: a link into the store (dangling is enough), and a link leading out of HOME.
for target in /nix/store/0000-fake/config.toml "$T/elsewhere.toml"; do
  rm -f "$CFG"
  cp "$T/orig.toml" "$T/elsewhere.toml"
  ln -s "$target" "$CFG"
  audit --apply
  has 'Nix-managed'
  has '>     allow = ["pnpm install"'
  [ -L "$CFG" ] || fail 'managed link replaced'
  cmp -s "$T/elsewhere.toml" "$T/orig.toml" || fail 'managed target changed'
done

# No config yet: created, and it loads.
rm "$CFG"
audit --apply
# Capture first: grep -q closing the pipe makes cdamux panic on EPIPE under pipefail.
CHECK="$("$CDAMUX_BIN" config check --project "$P")"
case "$CHECK" in root*|*$'\n'root*) ;; *) fail 'new config lacks the root' ;; esac

# --read-only writes nothing; a linked state file is never followed.
rm -rf "$P/.cda"
audit --read-only
[ ! -e "$P/.cda" ] || fail 'read-only wrote .cda'
mkdir "$P/.cda"
ln -s "$T/orig.toml" "$P/.cda/onboard.json"
if bash "$AUDIT" "$P" >/dev/null 2>&1; then fail 'followed a symlinked state file'; fi
grep -qF '# keep me' "$T/orig.toml" || fail 'symlink target overwritten'

# ADR-025: the old layout is reported with the migration command; foam/ is not.
rm "$P/.cda/onboard.json"
audit --read-only
hasnt 'old layout'
has 'missing: foam/prd'
mkdir -p "$P/plans"
printf '# PLAN-1\n' >"$P/plans/PLAN-1-x.md"
git -C "$P" add plans
audit --read-only
has 'old layout: prd/ and plans/ belong under foam/'
has "fix: bash $ROOT/skills/core/cda-foam/scripts/migrate-layout.sh $P"
hasnt 'missing: foam/plans'

# Grants: proposed with the mapping's values, never written; reported once set.
git -C "$P" remote add origin git@github.com:o/r.git
printf 'vault = "v1"   # id\nfolder = "docs/foam"\n' >"$P/.fluffmind.toml"
rm -f "$CFG"
audit --apply
has 'optional worker grants'
has 'missing: github_read (optional, not granted)'
has 'fluffmind = { vault = "v1", folder = "docs/foam" }'
if grep -Eq 'github_read|fluffmind' "$CFG"; then fail '--apply wrote a grant'; fi
# A `~` key and a sub-table both count.
printf '[worker.projects."~/dev/app".fluffmind]\nvault = "v1"\nfolder = "foam"\n' >>"$CFG"
audit --read-only
has 'ok: fluffmind granted'
has 'missing: github_read'
hasnt 'fluffmind = {'
printf 'schema_version = 1\n[worker.projects."%s"]\ngithub_read = true\nfluffmind = { vault = "v1", folder = "" }\n' "$P" >"$CFG"
audit --read-only
has 'ok: github_read granted'
has 'ok: fluffmind granted'
hasnt 'optional worker grants'

# A grant cdamux refuses is not reported as granted.
grants() { printf 'schema_version = 1\n%s\n' "$1" >"$CFG"; audit --read-only; }
table="[worker.projects.\"$P\"]"
for bad in 'vault = "<vault id>", folder = "foam"' 'vault = "-x", folder = "foam"' \
  'vault = "v1", folder = "../x"' 'vault = "v1", folder = "/foam"' 'vault = "v1", folder = "a//b"' \
  'vault = "v1", folder = "<folder>%"' 'vault = "v1", folder = "f", server = "file:///x"'; do
  grants "$table
fluffmind = { $bad }"
  has 'fluffmind grant is invalid'
  hasnt 'ok: fluffmind granted'
done
# Dotted and inline forms are read too.
grants "[worker.projects]
\"$P\".github_read = true
\"$P\".fluffmind.vault = \"v1\"
\"$P\".fluffmind.folder = \"foam/\""
has 'ok: github_read granted'
has 'ok: fluffmind granted'
grants "[worker.projects]
\"$P\" = { github_read = true, fluffmind = { vault = \"v1\", folder = \"..\" } }"
has 'ok: github_read granted'
has 'refused folder'

# Hostile or invalid mapping values are never proposed.
rm "$CFG"
for bad in '..' '../x' '/etc' '-x' 'a//b' 'x" }\ngithub_read = true' '$(id)' 'a%2e' 'a\\b'; do
  printf 'vault = "-%s"\nfolder = "%s"\n' "$bad" "$bad" >"$P/.fluffmind.toml"
  audit --read-only
  has 'fluffmind = { vault = "<vault id>", folder = "<folder>" }'
done

# Origins cdamux refuses get no github_read proposal.
for url in https://evilgithub.com/o/r https://github.com/o/r/extra https://github.com/-o/r https://user@github.com/o/r; do
  git -C "$P" remote set-url origin "$url"
  audit --read-only
  hasnt 'github_read = true'
  has 'github_read: cdamux needs'
done

# The validator itself.
for bad in pnpm 'pnpm exec' npx bash env; do
  if "$CDAMUX_BIN" config check --allow "$bad" >/dev/null 2>&1; then fail "config check accepts $bad"; fi
done
echo 'ok test_onboard_audit'
