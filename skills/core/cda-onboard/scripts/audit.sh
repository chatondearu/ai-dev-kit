#!/usr/bin/env bash
# cda-onboard audit: report what a project lacks for the kit, with the fix for each item.
#
#   audit.sh [--apply] [--read-only] [PROJECT_DIR]
#
# Default: report, show the cdamux config diff, write .cda/onboard.json.
# --apply      also append the shown blocks to the cdamux user config (never from an agent
#              session, never on a Nix-managed config).
# --read-only  write nothing at all.
# Env: CDAMUX_BIN (cdamux binary), CDA_ONBOARD_DOCTOR (doctor script, empty = skip).
# bash 3.2 compatible (macOS).
set -euo pipefail

APPLY=0
READ_ONLY=0
PROJECT=.
while [ $# -gt 0 ]; do
  case "$1" in
    --apply) APPLY=1 ;;
    --read-only) READ_ONLY=1 ;;
    -h | --help) sed -n '2,12p' "$0"; exit 0 ;;
    -*) printf 'audit: unknown flag %s\n' "$1" >&2; exit 2 ;;
    *) PROJECT="$1" ;;
  esac
  shift
done
[ "$APPLY$READ_ONLY" != 11 ] || { echo 'audit: --apply and --read-only conflict' >&2; exit 2; }
[ -d "$PROJECT" ] || { printf 'audit: not a directory: %s\n' "$PROJECT" >&2; exit 2; }

SKILL_DIR="$(cd -P "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
KIT="$(cd -P "$SKILL_DIR/../../.." && pwd -P)"
CDAMUX="${CDAMUX_BIN:-cdamux}"
have() { command -v "$1" >/dev/null 2>&1; }

ROOT="$(git -C "$PROJECT" rev-parse --show-toplevel 2>/dev/null || true)"
MAIN=''
if [ -n "$ROOT" ]; then
  # Same as worker_optin.rs main_checkout: parent of the git common dir.
  _common="$(git -C "$ROOT" rev-parse --path-format=absolute --git-common-dir)"
  MAIN="$(cd -P "$(dirname "$_common")" && pwd -P)"
else
  ROOT="$(cd -P "$PROJECT" && pwd -P)"
fi

# --- report -------------------------------------------------------------------
ITEMS="$(mktemp)"
TMP_CFG="$(mktemp)"
trap 'rm -f "$ITEMS" "$TMP_CFG"' EXIT
# item <area> <ok|missing|stale|unsupported> <text> [fix]
item() {
  local rank
  case "$2" in missing) rank=1 ;; stale) rank=2 ;; unsupported) rank=3 ;; *) rank=4 ;; esac
  printf '%s\t%s\t%s\t%s\t%s\n' "$1" "$rank" "$2" "$3" "${4:-}" >>"$ITEMS"
}
report() {
  local area rows status text fix
  for area in kit agents/foam toolchain cdamux modules; do
    rows="$(awk -F '\t' -v a="$area" '$1 == a' "$ITEMS" | sort -s -t "$(printf '\t')" -k2,2n)"
    [ -n "$rows" ] || continue
    printf '\n## %s\n' "$area"
    # awk, not `read`: a tab IFS would merge an empty field.
    while IFS= read -r line; do
      status="$(printf '%s' "$line" | cut -f3)"
      text="$(printf '%s' "$line" | cut -f4)"
      fix="$(printf '%s' "$line" | cut -f5)"
      printf -- '- %s: %s\n' "$status" "$text"
      [ -z "$fix" ] || printf '  fix: %s\n' "$fix"
    done <<<"$rows"
  done
}

# --- kit ----------------------------------------------------------------------
case "$SKILL_DIR" in
  /nix/store/*)
    _rest="${SKILL_DIR#/nix/store/}"
    KIT_REV="/nix/store/${_rest%%/*}"
    ;;
  *)
    KIT_REV="$KIT"
    if _sha="$(git -C "$KIT" rev-parse HEAD 2>/dev/null)"; then KIT_REV="$KIT@$_sha"; fi
    ;;
esac
item kit ok "kit $KIT_REV"

# Per-client rows: clients.md.
skills_dir() {
  case "$1" in
    claude) printf '%s' "${CLAUDE_CONFIG_DIR:-$HOME/.claude}/skills" ;;
    cursor) printf '%s' "${CURSOR_HOME:-$HOME/.cursor}/skills" ;;
    opencode) printf '%s' "${XDG_CONFIG_HOME:-$HOME/.config}/opencode/skills" ;;
    antigravity) printf '%s' "${GEMINI_HOME:-$HOME/.gemini}/config/skills" ;;
  esac
}
for pair in claude:claude cursor:cursor-agent opencode:opencode codex:codex antigravity:agy grok:grok pi:pi; do
  client="${pair%%:*}"
  have "${pair#*:}" || continue
  case "$client" in
    claude | cursor | opencode | antigravity)
      if [ -e "$(skills_dir "$client")/cda-dev" ]; then
        item kit ok "$client: kit skills linked"
      else
        item kit missing "$client: kit skills not linked in $(skills_dir "$client")" "bash $KIT/install.sh --$client"
      fi
      ;;
    codex) item kit unsupported "codex: install.sh links no skills for it (project AGENTS.md only)" ;;
    *) item kit unsupported "$client: no row in cda-onboard/clients.md, nothing read or written" ;;
  esac
done

DOCTOR="${CDA_ONBOARD_DOCTOR-$KIT/scripts/doctor.sh}"
if [ -n "$DOCTOR" ] && [ -f "$DOCTOR" ]; then
  if _doc="$(bash "$DOCTOR" 2>&1)"; then _status=ok; else _status=missing; fi
  item kit "$_status" "doctor.sh $(printf '%s\n' "$_doc" | grep '^result:' || echo 'gave no result')"
  while IFS= read -r line; do
    case "$line" in
      '  miss '*) item kit missing "doctor: ${line#  miss }" "docs/recommended.md" ;;
      '  warn '*) item kit stale "doctor: ${line#  warn }" "docs/recommended.md" ;;
    esac
  done <<<"$_doc"
fi

# --- agents / foam ------------------------------------------------------------
SETUP="$KIT/skills/core/cda-agents/scripts/setup-agents.sh"
[ -f "$SETUP" ] || SETUP='<kit>/skills/core/cda-agents/scripts/setup-agents.sh'
SETUP_CMD="bash $SETUP --type auto"
if [ ! -f "$ROOT/AGENTS.md" ]; then
  item agents/foam missing 'AGENTS.md' "$SETUP_CMD $ROOT"
elif ! grep -qF '<!-- agents-setup:managed -->' "$ROOT/AGENTS.md"; then
  item agents/foam stale 'AGENTS.md has no kit managed block' "$SETUP_CMD $ROOT"
else
  item agents/foam ok 'AGENTS.md'
fi
for path in foam/index.md foam/prd foam/plans; do
  if [ -e "$ROOT/$path" ]; then
    item agents/foam ok "$path"
  elif [ "$path" = foam/index.md ] || [ ! -e "$ROOT/${path#foam/}" ]; then
    item agents/foam missing "$path" "$SETUP_CMD --init-foam $ROOT"
  fi
done
# ADR-025: kit documents tracked in a root prd/ or plans/ are the old layout.
if [ -n "$MAIN" ] && [ -n "$(git -C "$ROOT" ls-files -- 'prd/PRD-*' prd/template.md 'plans/PLAN-*' plans/template.md)" ]; then
  item agents/foam stale 'old layout: prd/ and plans/ belong under foam/ (ADR-025)' \
    "bash $KIT/skills/core/cda-foam/scripts/migrate-layout.sh $ROOT"
fi

# --- toolchain ----------------------------------------------------------------
PM=''
PKG="$ROOT/package.json"
pkg() { jq -r "$1" "$PKG" 2>/dev/null || true; }
if [ -f "$PKG" ]; then
  if have jq && jq -e . "$PKG" >/dev/null 2>&1; then
    _spec="$(pkg '.packageManager // empty')"
    PM="${_spec%%@*}"
    case "$PM" in
      pnpm | npm | yarn | bun) ;;
      *)
        _spec=''
        if [ -f "$ROOT/pnpm-lock.yaml" ]; then PM=pnpm
        elif [ -f "$ROOT/yarn.lock" ]; then PM=yarn
        elif [ -f "$ROOT/bun.lock" ] || [ -f "$ROOT/bun.lockb" ]; then PM=bun
        else PM=npm; fi
        ;;
    esac
  else
    item toolchain unsupported 'package.json not read: jq missing or invalid JSON' 'install jq on the host (ADR-001)'
  fi
fi

MISE=''
for f in mise.toml .mise.toml; do
  if [ -f "$ROOT/$f" ]; then MISE="$f"; break; fi
done
PINS='' # not LINES: bash owns that name
[ ! -f "$PKG" ] || PINS='node = "<version>"'
if [ -n "$PM" ] && [ "$PM" != npm ]; then
  _ver='<version>'
  case "${_spec:-}" in *@*) _ver="${_spec#*@}"; _ver="${_ver%%+*}" ;; esac
  PINS="$PINS, $PM = \"$_ver\""
fi
[ ! -f "$ROOT/Cargo.toml" ] || PINS="${PINS:+$PINS, }rust = \"stable\""
[ ! -f "$ROOT/go.mod" ] || PINS="${PINS:+$PINS, }go = \"<version>\""
[ ! -f "$ROOT/pyproject.toml" ] || PINS="${PINS:+$PINS, }python = \"<version>\""

if [ -n "$MISE" ]; then
  item toolchain ok "$MISE"
  if [ -n "$PM" ] && [ "$PM" != npm ] && ! grep -Eq "^[[:space:]]*\"?($PM|corepack)\"?[[:space:]]*=|corepack" "$ROOT/$MISE"; then
    item toolchain missing "$PM is not pinned in $MISE" "ask the owner, then add under [tools]: $PM = \"<version>\""
  fi
elif [ -n "$PINS" ]; then
  item toolchain missing 'no mise.toml in an app repo (ADR-013)' "ask the owner, then create mise.toml with [tools]: $PINS"
else
  item toolchain ok 'no app manifest: nothing to pin'
fi
[ ! -f "$ROOT/flake.nix" ] || item toolchain ok 'flake.nix (nix-develop-shell: last resort only)'
if [ -f "$ROOT/.envrc" ]; then
  item toolchain ok '.envrc'
elif [ -f "$ROOT/flake.nix" ] || [ -n "$MISE" ]; then
  item toolchain missing '.envrc' 'run skill nix-direnv-setup'
fi

# --- cdamux -------------------------------------------------------------------
# Command prefixes from the project's own tooling; `cdamux config check` filters them.
candidates() {
  local name run exec_ r
  if [ -n "$PM" ]; then
    printf '%s install\n' "$PM"
    case "$PM" in pnpm | yarn) run="$PM" ;; *) run="$PM run" ;; esac
    exec_="$PM exec"
    [ "$PM" != bun ] || exec_='bun x'
    while IFS= read -r name; do
      case "$name" in
        *[[:space:]]* | *update* | *install* | *watch*) ;;
        build) printf '%s build\n' "$run" ;;
        test | test:* | e2e | e2e:*) printf '%s run %s\n' "$PM" "$name" ;;
      esac
    done <<<"$(pkg '.scripts // {} | keys_unsorted[]')"
    for name in playwright vitest; do
      r="$(pkg "((.dependencies // {}) + (.devDependencies // {})) | keys[] | select(. == \"$name\" or . == \"@$name/test\")")"
      [ -z "$r" ] || printf '%s %s\n' "$exec_" "$name"
    done
  fi
  [ ! -f "$ROOT/Cargo.toml" ] || printf 'cargo build\ncargo test\n'
  for r in justfile Justfile; do
    [ -f "$ROOT/$r" ] || continue
    sed -nE 's/^(build|check|lint|test[A-Za-z0-9_-]*|e2e[A-Za-z0-9_-]*)([[:space:]][^:=]*)?:([^=].*)?$/just \1/p' "$ROOT/$r"
    break
  done
  if [ -f "$ROOT/Makefile" ]; then
    sed -nE 's/^(build|check|lint|test[A-Za-z0-9_-]*|e2e[A-Za-z0-9_-]*)[[:space:]]*:([^=].*)?$/make \1/p' "$ROOT/Makefile"
  fi
}

CONFIG="${CDAMUX_CONFIG:-${XDG_CONFIG_HOME:-$HOME/.config}/cdamux/config.toml}"
CDAMUX_VERSION=''
BLOCK=''
# Opt-in grants of the project (never part of BLOCK: --apply does not write them).
ASK_GITHUB=0
ASK_NOTES=0
# The grant keys set for checkout $1, from its [worker.projects] table headers.
granted_keys() {
  [ -f "$CONFIG" ] || return 0
  awk '
    /^[[:space:]]*\[/ {
      key = ""
      line = $0
      if (!sub(/^[[:space:]]*\[[[:space:]]*worker\.projects\./, "", line)) next
      q = substr(line, 1, 1)
      if (q != "\"" && q != "\047") next
      line = substr(line, 2)
      end = index(line, q)
      if (!end) next
      key = substr(line, 1, end - 1)
      rest = substr(line, end + 1)
      if (rest ~ /^\.fluffmind[[:space:]]*\]/) print key "\tfluffmind"
      if (rest !~ /^[[:space:]]*\]/) key = ""
      next
    }
    key == "" { next }
    /^[[:space:]]*github_read[[:space:]]*=[[:space:]]*true/ { print key "\tgithub_read" }
    /^[[:space:]]*fluffmind[[:space:]]*[=.]/ { print key "\tfluffmind" }
  ' "$CONFIG" | while IFS="$(printf '\t')" read -r key name; do
    # Same as worker_optin.rs: `~` expanded, then canonical.
    case "$key" in "~") key="$HOME" ;; "~/"*) key="$HOME/${key#??}" ;; esac
    if [ "$(cd -P "$key" 2>/dev/null && pwd -P)" = "$1" ]; then printf '%s\n' "$name"; fi
  done
}
# grant <key> <cdamux worker subcommand>: report it; true when it is worth proposing.
grant() {
  if ! "$CDAMUX" worker help "$2" >/dev/null 2>&1; then
    item cdamux stale "cdamux $CDAMUX_VERSION has no \`worker $2\`: $1 would do nothing" 'update the kit / cdamux, then rerun'
  elif printf '%s\n' "$GRANTED" | grep -qx "$1"; then
    item cdamux ok "$1 granted to sandboxed workers"
  else
    item cdamux missing "$1 (optional, not granted)" 'optional worker grants (below)'
    return 0
  fi
  return 1
}
if ! have "$CDAMUX"; then
  item cdamux missing 'cdamux not on PATH: no root or allow entry proposed' 'nix build .#cdamux, or cda.aitools.cdamux.enable'
else
  CDAMUX_VERSION="$("$CDAMUX" --version 2>/dev/null | awk '{print $NF; exit}' || true)"
  if ! "$CDAMUX" config check --help >/dev/null 2>&1; then
    item cdamux stale "cdamux $CDAMUX_VERSION has no \`config check\`: no root or allow entry proposed" 'update the kit / cdamux, then rerun'
  elif [ -z "$MAIN" ]; then
    item cdamux unsupported 'not a git repository: worker opt-in is keyed by the main checkout' 'git init'
  else
    rc=0
    _out="$("$CDAMUX" config check --project "$MAIN" 2>"$TMP_CFG")" || rc=$?
    if [ "$rc" -ge 2 ]; then
      item cdamux stale "$CONFIG does not load: $(tr '\n\t' '  ' <"$TMP_CFG")" 'fix the file, then rerun'
    else
      while IFS= read -r line; do
        [ -z "$line" ] || item cdamux stale "$line" "remove it from $CONFIG: worker spawn is refused"
      done <"$TMP_CFG"
      ADD_ROOT=''
      if printf '%s\n' "$_out" | grep -q '^root'; then
        item cdamux ok "$MAIN is under a [[projects.roots]] entry"
      else
        ADD_ROOT="$(dirname "$MAIN")"
        case "$ADD_ROOT" in / | "$HOME") ADD_ROOT="$MAIN" ;; esac
        item cdamux missing "$MAIN is under no [[projects.roots]] entry" "add root $ADD_ROOT (below)"
      fi
      present="$(printf '%s\n' "$_out" | sed -n "s/^ok$(printf '\t')//p")"
      ADD=''
      while IFS= read -r entry; do
        [ -n "$entry" ] || continue
        if printf '%s\n' "$present" | grep -qxF -- "$entry"; then
          item cdamux ok "allow \"$entry\""
        elif "$CDAMUX" config check --allow "$entry" >/dev/null 2>&1; then
          item cdamux missing "allow \"$entry\"" 'worker opt-in (below)'
          ADD="${ADD:+$ADD, }\"$entry\""
        fi
      done <<<"$(candidates | awk '!seen[$0]++')"
      [ -z "$ADD$present" ] || item cdamux unsupported 'cdamux run workers ignore [worker.projects] unless ORCH_GUARD=text (card worker-readonly-allowlist)'

      esc() { printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g'; }
      case "$MAIN" in
        *[[:cntrl:]]*) item cdamux unsupported 'checkout path holds a control character: edit the config by hand' ;;
        *)
          [ -z "$ADD_ROOT" ] || BLOCK="[[projects.roots]]
path = \"$(esc "$ADD_ROOT")\""
          [ -z "$ADD" ] || BLOCK="${BLOCK:+$BLOCK

}[worker.projects.\"$(esc "$MAIN")\"]
allow = [$ADD]"
          GRANTED="$(granted_keys "$MAIN")"
          case "$(git -C "$MAIN" remote get-url origin 2>/dev/null || true)" in
            *github.com[:/]*) if grant github_read gh-read; then ASK_GITHUB=1; fi ;;
            *) item cdamux unsupported 'github_read: origin is not on github.com' ;;
          esac
          if grant fluffmind note; then ASK_NOTES=1; fi
          ;;
      esac
    fi
  fi
fi

# --- modules ------------------------------------------------------------------
STATE="$ROOT/.cda/onboard.json"
MODULES='[]'
if [ -f "$STATE" ] && have jq; then
  MODULES="$(jq -c '.modules // []' "$STATE" 2>/dev/null || echo '[]')"
  [ -n "$MODULES" ] || MODULES='[]' # an empty file gives jq no output
fi
for module in graphify playwright prototype floorplan context7; do
  case "$MODULES" in
    *"\"$module\""*) item modules ok "$module enabled" ;;
    *) item modules missing "$module (optional, not enabled)" 'enable recipes: card onboard-enable' ;;
  esac
done

printf '# cda-onboard audit: %s\n' "$ROOT"
report

# --- cdamux config write path (PRD-cda-onboard Q2a) ---------------------------
# True when a path or one of its parents is a link into the Nix store, or a link leading
# out of $HOME (a config manager we do not know): change it on the host.
nix_managed() {
  local p="$1" hop target n real home_real
  home_real="$(readlink -f "$HOME" 2>/dev/null || printf '%s' "$HOME")"
  # Stops at $HOME: a home reached through a system link (/home → /var/home) is not managed.
  while [ "$p" != / ] && [ "$p" != . ] && [ "$p" != "$HOME" ]; do
    case "$p" in /nix/store/*) return 0 ;; esac
    hop="$p"
    n=0
    while [ -L "$hop" ] && [ "$n" -lt 40 ]; do
      target="$(readlink "$hop")"
      case "$target" in /*) hop="$target" ;; *) hop="$(dirname "$hop")/$target" ;; esac
      case "$hop" in /nix/store/*) return 0 ;; esac
      n=$((n + 1))
    done
    if [ -L "$p" ]; then
      real="$(readlink -f "$p" 2>/dev/null || true)"
      case "$real" in "$home_real"/*) ;; *) return 0 ;; esac
    fi
    p="$(dirname "$p")"
  done
  return 1
}

if [ -n "$BLOCK" ]; then
  printf '\n## cdamux config changes (%s)\n\n' "$CONFIG"
  if [ -n "${CDAMUX_AGENT_ID:-}" ]; then
    printf '%s\n\n' "$BLOCK"
    echo 'CDAMUX_AGENT_ID is set: an agent never widens its own boundary (ADR-019). Nothing written;'
    echo 'the maintainer runs `cda-onboard audit` or adds the block by hand.'
  elif nix_managed "$CONFIG"; then
    printf '%s\n\n' "$BLOCK"
    echo 'The config is Nix-managed: nothing written. Prompt for an agent on the host config:'
    printf '\n> In the host config that deploys `cdamux/config.toml` (now %s), add this TOML:\n>\n' "$CONFIG"
    printf '%s\n' "$BLOCK" | sed 's/^/>     /'
    printf '>\n> Rebuild the host, then run `cda-onboard audit` again in %s.\n' "$ROOT"
  else
    # Append only: existing lines, comments and order are never rewritten.
    if [ -s "$CONFIG" ]; then
      SUFFIX="
$BLOCK
"
      [ -z "$(tail -c 1 "$CONFIG")" ] || SUFFIX="
$SUFFIX"
      cat "$CONFIG" >"$TMP_CFG"
    else
      SUFFIX="schema_version = 1

$BLOCK
"
      : >"$TMP_CFG"
    fi
    printf '%s' "$SUFFIX" >>"$TMP_CFG"
    rc=0
    CDAMUX_CONFIG="$TMP_CFG" "$CDAMUX" config check --project "$MAIN" >/dev/null 2>&1 || rc=$?
    if [ "$rc" -ge 2 ]; then
      printf '%s\n\n' "$BLOCK"
      echo 'Appending this would not parse (a table or key already exists): merge it by hand.'
    else
      _old="$CONFIG"
      [ -f "$_old" ] || _old=/dev/null
      diff -u -L "$CONFIG" -L "$CONFIG (proposed)" "$_old" "$TMP_CFG" || true
      if [ "$APPLY" = 1 ]; then
        mkdir -p "$(dirname "$CONFIG")"
        printf '%s' "$SUFFIX" >>"$CONFIG"
        "$CDAMUX" config check --project "$MAIN" >/dev/null || echo 'warning: cdamux config check fails on the new file' >&2
        printf '\nappended to %s\n' "$CONFIG"
      else
        printf '\nNot written. After the owner accepts this diff: rerun with --apply.\n'
      fi
    fi
  fi
fi

# --- optional worker grants: printed only, the owner adds them ----------------
# A value of the repo's .fluffmind.toml, only if made of the characters $2 allows.
mapping() {
  [ -f "$ROOT/.fluffmind.toml" ] || return 0
  # `|` delimits: the folder class holds a `/`.
  sed -nE "s|^[[:space:]]*$1[[:space:]]*=[[:space:]]*\"($2)\"[[:space:]]*(#.*)?\$|\1|p" "$ROOT/.fluffmind.toml" | head -n 1
}
if [ "$ASK_GITHUB$ASK_NOTES" != 00 ]; then
  printf '\n## optional worker grants (%s)\n\n' "$CONFIG"
  echo 'Off by default. Not written by this script, --apply included: the owner adds the lines they want.'
  if nix_managed "$CONFIG"; then
    echo 'The config is managed (a link into the Nix store or out of $HOME): add them in the config system that deploys it, then rebuild.'
  fi
  printf '\n[worker.projects."%s"]\n' "$(esc "$MAIN")"
  [ "$ASK_GITHUB" = 0 ] || echo 'github_read = true'
  _vault=''
  _folder=''
  if [ "$ASK_NOTES" = 1 ]; then
    _vault="$(mapping vault '[A-Za-z0-9:_.-]+')"
    _folder="$(mapping folder '[A-Za-z0-9_./ -]*')"
    printf 'fluffmind = { vault = "%s", folder = "%s" }\n' "${_vault:-<vault id>}" "${_folder:-<folder>}"
  fi
  printf '\nIf the file or a block above already has this table, add the keys inside it (a second header does not parse).\n'
  if [ "$ASK_GITHUB" = 1 ]; then
    printf '\ngithub_read exposes: every issue, PR, comment, review and CI log of this repo that your gh login reads.\n'
    echo 'That text is written by others and can try to steer the worker. Read only; no token enters the sandbox.'
    if ! have gh; then
      echo 'Prerequisite: gh is not on PATH; install it, then `gh auth login`.'
    elif gh auth token --hostname github.com >/dev/null 2>&1; then
      echo 'Prerequisite: gh is logged in to github.com.'
    else
      echo 'Prerequisite: gh is not logged in; run `gh auth login`.'
    fi
  fi
  if [ "$ASK_NOTES" = 1 ]; then
    printf '\nfluffmind exposes: reading AND changing the notes under that folder with your credentials (folder = "":\n'
    echo 'the whole vault); `move` rewrites links anywhere in the vault; note text can try to steer the worker.'
    [ -z "$_vault$_folder" ] || echo 'vault / folder come from .fluffmind.toml, which anyone editing the repo can change: check them.'
    if have fluffmind; then
      echo 'Prerequisite: fluffmind is on PATH; it must also be logged in for that vault (skill cda-fluffmind).'
    else
      echo 'Prerequisite: fluffmind is not on PATH; install it and log in (skill cda-fluffmind).'
    fi
  fi
  printf '\nAfter a cdamux update: `cdamux restart --all`. Only workers spawned after the grant are told the commands.\n'
fi

# --- state file ---------------------------------------------------------------
if [ "$READ_ONLY" = 1 ]; then
  printf '\nread-only: %s not written\n' "$STATE"
  exit 0
fi
# A committed link would redirect the write outside the project.
if [ -L "$ROOT/.cda" ] || [ -L "$STATE" ]; then
  printf '\n%s is a symlink: not written\n' "$STATE" >&2
  exit 1
fi
if [ -f "$STATE" ]; then
  if ! have jq; then
    printf '\n%s kept: jq is needed to update it\n' "$STATE"
    exit 0
  fi
  # Unchanged facts keep the file (and its date): a second audit changes nothing.
  if jq -e --arg k "$KIT_REV" --arg c "$CDAMUX_VERSION" \
    '.schema == 1 and .kit_rev == $k and .cdamux_version == $c' "$STATE" >/dev/null 2>&1; then
    printf '\n%s unchanged\n' "$STATE"
    exit 0
  fi
fi
json() { printf '"%s"' "$(printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g')"; }
mkdir -p "$ROOT/.cda"
printf '{\n  "schema": 1,\n  "kit_rev": %s,\n  "cdamux_version": %s,\n  "modules": %s,\n  "audited_at": "%s"\n}\n' \
  "$(json "$KIT_REV")" "$(json "$CDAMUX_VERSION")" "$MODULES" "$(date +%Y-%m-%d)" >"$STATE"
printf '\nwrote %s (commit it)\n' "$STATE"
