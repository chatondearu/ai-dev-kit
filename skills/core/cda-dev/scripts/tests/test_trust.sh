#!/usr/bin/env bash
# Worktree trust preflight (#531): fake mise / direnv / cdamux, test Claude config only.
set -euo pipefail
TROOT="$(cd "$(dirname "$0")" && pwd)"
source "$TROOT/helpers.sh"
source "$TROOT/../lib/agents.sh"

TMP="$(cd "$(mktemp -d)" && pwd -P)"
trap 'rm -rf "$TMP"' EXIT
CFG="$CLAUDE_CONFIG_DIR/.claude.json"

# make_repo <name> [files...]: a repo with those files committed and a linked worktree.
make_repo() {
  local r="$TMP/$1" f
  shift
  git init -q -b main "$r"
  for f in "$@"; do : >"$r/$f"; git -C "$r" add -f "$f"; done
  git -C "$r" -c user.name=t -c user.email=t@t -c commit.gpgsign=false commit -q --allow-empty -m init
  git -C "$r" worktree add -q -b w "$r/.orch/worktrees/w"
}

BIN="$TMP/bin"
mkdir -p "$BIN"
BASH_BIN="$(command -v bash)"
# Each prints $FAKE_<TOOL>, or $FAKE_DENY when run in $FAKE_DENY_DIR.
for c in mise direnv; do
  printf '#!%s\nif [ "$PWD" = "${FAKE_DENY_DIR:-}" ]; then printf "%%s\\n" "$FAKE_DENY"; else printf "%%s\\n" "$FAKE_%s"; fi\n' \
    "$BASH_BIN" "${c^^}" >"$BIN/$c"
done
# cdamux stand-in: records the call, fails like an old binary unless FAKE_CDAMUX=ok.
printf '#!%s\necho "$*" >>"%s/cdamux.calls"\n[ "${FAKE_CDAMUX:-}" = ok ] || { echo "error: unrecognized subcommand" >&2; exit 2; }\n' \
  "$BASH_BIN" "$TMP" >"$BIN/cdamux"
chmod +x "$BIN"/*
export PATH="$BIN:$PATH" FAKE_MISE="" FAKE_DIRENV="" FAKE_CDAMUX=""
unset DIRENV_CONFIG

preflight() {
  rc=0
  err="$(orch_trust_preflight "$@" 2>&1)" || rc=$?
}

# No trust files: only claude needs something.
make_repo plain
R="$TMP/plain" W="$TMP/plain/.orch/worktrees/w"
FAKE_MISE="x: untrusted" preflight "$R" "$W" codex
assert_eq "$rc" 0 "no mise.toml / .envrc: nothing to check"
preflight "$R" "$R" claude
assert_eq "$rc" 0 "not a linked worktree: skipped"

# mise
make_repo tools mise.toml .envrc
R="$TMP/tools" W="$TMP/tools/.orch/worktrees/w"
export FAKE_DIRENV="Found RC allowed 0"
FAKE_MISE="$R: trusted" FAKE_DENY="$W: untrusted" FAKE_DENY_DIR="$W" preflight "$R" "$W" codex
assert_eq "$rc" 1 "untrusted mise.toml refused"
assert_contains "$err" "$W/mise.toml is not trusted by mise: add \"$R\" to trusted_config_paths" "mise line names file and config"
assert_eq "$(printf '%s\n' "$err" | wc -l | tr -d ' ')" 1 "one line"
FAKE_MISE="something else" preflight "$R" "$W" codex
assert_eq "$rc" 1 "unknown mise output refused"
export FAKE_MISE="$R: trusted"
preflight "$R" "$W" codex
assert_eq "$rc" 0 "trusted mise.toml and allowed .envrc"

# direnv
FAKE_DIRENV="Found RC allowed 1" preflight "$R" "$W" codex
assert_eq "$rc" 1 "blocked .envrc refused"
assert_contains "$err" "$R/.envrc is not allowed by direnv: add \"$R/\" to prefix under [whitelist]" "direnv line names file and config"
assert_contains "$err" "in ${XDG_CONFIG_HOME:-$HOME/.config}/direnv/direnv.toml" "default direnv config path"
DIRENV_CONFIG=/etc/direnv FAKE_DIRENV="Found RC allowed 1" preflight "$R" "$W" codex
assert_contains "$err" "in /etc/direnv/direnv.toml" "DIRENV_CONFIG names the effective file"
FAKE_DENY="Found RC allowed 1" FAKE_DENY_DIR="$R" preflight "$R" "$W" codex
assert_eq "$rc" 1 "trusted worktree of an untrusted source refused"
FAKE_DIRENV="Found RC allowed true" preflight "$R" "$W" codex
assert_eq "$rc" 0 "older direnv status format"

# Claude folder trust
R="$TMP/plain" W="$TMP/plain/.orch/worktrees/w"
preflight "$R" "$W" claude
assert_eq "$rc" 1 "untrusted source refused"
assert_contains "$err" "set projects.\"$R\".hasTrustDialogAccepted = true in $CFG" "line names the source entry"
assert_eq "$([ -e "$TMP/cdamux.calls" ] && echo called || echo none)" none "untrusted source: nothing asked to write"
orch_test_trust_claude "$R"
preflight "$R" "$W" claude
assert_eq "$rc" 1 "no cdamux able to copy trust: refused"
assert_contains "$err" "set projects.\"$W\".hasTrustDialogAccepted = true" "line names the worktree entry"
FAKE_CDAMUX=ok preflight "$R" "$W" claude
assert_eq "$rc" 0 "trusted source: cdamux copies the trust"
assert_contains "$(cat "$TMP/cdamux.calls")" "worker trust --repo $R $W" "cdamux called with repo and worktree"
orch_test_trust_claude "$W"
preflight "$R" "$W" claude
assert_eq "$rc" 0 "already trusted worktree"

# orch_agent_run refuses before the agent starts.
make_repo run
printf '#!%s\necho agent-started\n' "$BASH_BIN" >"$BIN/claude"
chmod +x "$BIN/claude"
echo hi >"$TMP/prompt"
rc=0
out="$(ORCH_AGENT=claude ORCH_REPO="$TMP/run" orch_agent_run "$TMP/run/.orch/worktrees/w" "$TMP/prompt" 2>&1)" || rc=$?
assert_eq "$rc" 1 "orch_agent_run refuses an untrusted worktree"
assert_contains "$out" "trust: $TMP/run is not a trusted Claude folder" "with the trust line"
case "$out" in *agent-started*) assert_eq started refused "agent must not start" ;; esac

summary
