#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
FAILS=0
assert_eq() {
  if [ "$1" != "$2" ]; then
    echo "FAIL: $3 (got '$1' want '$2')" >&2
    FAILS=$((FAILS + 1))
  else
    echo "ok: $3"
  fi
}
assert_contains() {
  if ! printf '%s' "$1" | grep -q "$2"; then
    echo "FAIL: $3 (missing '$2')" >&2
    FAILS=$((FAILS + 1))
  else
    echo "ok: $3"
  fi
}

FAKE="$(mktemp -d)"
_ORIG_PATH="$PATH"
STUB_BASH="$(command -v bash)"
trap 'PATH="$_ORIG_PATH"; rm -rf "$FAKE"' EXIT

# Empty PATH except stub git — expect FAIL (no agent)
cat >"$FAKE/git" <<EOF
#!$STUB_BASH
echo "git version stub"
EOF
chmod +x "$FAKE/git"

# Keep coreutils; hide real agent CLIs behind FAKE. A dir holding one is mirrored
# without them, not dropped: NixOS sw/bin mixes them with coreutils.
AGENT_CLIS=(agent cursor-agent grok claude opencode codex)
stub_path() {
  local clean="$FAKE" d n m i=0
  local IFS=:
  for d in /usr/bin /bin $_ORIG_PATH; do
    [ -z "$d" ] && continue
    for n in "${AGENT_CLIS[@]}"; do
      [ -x "$d/$n" ] || continue
      i=$((i + 1))
      m="$FAKE/.path$i"
      rm -rf "$m" && mkdir -p "$m"
      ln -s "$d"/* "$m/" 2>/dev/null || true
      for n in "${AGENT_CLIS[@]}"; do rm -f "$m/$n"; done
      d="$m"
      break
    done
    clean="${clean}:$d"
  done
  printf '%s\n' "$clean"
}
DPATH="$(stub_path)"

set +e
out="$(PATH="$DPATH" HOME="$FAKE/home" "$STUB_BASH" "$ROOT/scripts/doctor.sh" 2>&1)"
rc=$?
set -e
assert_eq "$rc" "1" "doctor fails without agent CLI"
assert_contains "$out" "no agent CLI" "mentions missing agent"

cat >"$FAKE/claude" <<EOF
#!$STUB_BASH
true
EOF
chmod +x "$FAKE/claude"
mkdir -p "$FAKE/home/.cursor/skills/cda-dev"
DPATH="$(stub_path)"

set +e
out2="$(PATH="$DPATH" HOME="$FAKE/home" CURSOR_HOME="$FAKE/home/.cursor" "$STUB_BASH" "$ROOT/scripts/doctor.sh" 2>&1)"
rc2=$?
set -e
assert_eq "$rc2" "0" "doctor OK with claude stub"
assert_contains "$out2" "ok   claude" "reports claude"
assert_contains "$out2" "recommended tools" "points at recommended.md"
assert_contains "$out2" "Host tools" "reports host tools section"
assert_contains "$out2" "jq" "reports jq"
assert_contains "$out2" "flock" "reports flock"
assert_contains "$out2" "graphify" "mentions graphify optional"
assert_contains "$out2" "CDA_GRAPHIFY" "mentions CDA_GRAPHIFY"

# Graphify present + CDA_GRAPHIFY=1 → ok lines
cat >"$FAKE/graphify" <<EOF
#!$STUB_BASH
true
EOF
chmod +x "$FAKE/graphify"
DPATH="$(stub_path)"
set +e
out_gf="$(PATH="$DPATH" HOME="$FAKE/home" CURSOR_HOME="$FAKE/home/.cursor" CDA_GRAPHIFY=1 "$STUB_BASH" "$ROOT/scripts/doctor.sh" 2>&1)"
rc_gf=$?
set -e
assert_eq "$rc_gf" "0" "doctor OK with graphify stub"
assert_contains "$out_gf" "ok   graphify" "reports graphify ok"
assert_contains "$out_gf" "ok   CDA_GRAPHIFY=1" "reports CDA_GRAPHIFY"

# Stock bash < 4 (macOS /bin/bash 3.2): doctor itself must run and warn that orch needs 4+
if [ -x /bin/bash ] && [ "$(/bin/bash -c 'echo ${BASH_VERSINFO[0]}')" -lt 4 ]; then
  out3="$(PATH="$DPATH" HOME="$FAKE/home" CURSOR_HOME="$FAKE/home/.cursor" /bin/bash "$ROOT/scripts/doctor.sh" 2>&1)"
  assert_contains "$out3" "orch.sh needs bash 4+" "warns on bash < 4"
fi

# Cursor model ids in the tier table (ADR-010): warn on a missing id, never fail.
printf 'cursor\tsmall\t--model composer-2.5\ncursor\tmedium\t--model auto\ncursor\tlarge\t--model gone-model-1\n' >"$FAKE/tiers.tsv"
cat >"$FAKE/cursor-agent" <<EOF
#!$STUB_BASH
[ "\$1" = --list-models ] || exit 2
[ -z "\${STUB_FAIL:-}" ] || exit 1
printf 'Available models\n\n\033[1mauto\033[0m - Auto\ncomposer-2.5 - Composer 2.5\n'
[ -z "\${STUB_FULL:-}" ] || printf 'gone-model-1 - Gone\n'
EOF
chmod +x "$FAKE/cursor-agent"
DPATH="$(stub_path)"
cur_doctor() { PATH="$DPATH" HOME="$FAKE/home" CURSOR_HOME="$FAKE/home/.cursor" ORCH_TIERS_FILE="$FAKE/tiers.tsv" "$STUB_BASH" "$ROOT/scripts/doctor.sh" 2>&1; }
out_c="$(cur_doctor)" && rc_c=0 || rc_c=$?
assert_contains "$out_c" "warn cursor/large: model 'gone-model-1'" "warns on a model missing from --list-models"
assert_contains "$out_c" "ok   cursor/small: composer-2.5" "known model is ok"
assert_eq "$rc_c" "0" "missing cursor model does not change exit status"
out_c="$(STUB_FULL=1 cur_doctor)"
assert_eq "$(printf '%s' "$out_c" | grep -c 'warn cursor' || true)" "0" "no warning when every id is listed"
out_c="$(STUB_FAIL=1 cur_doctor)"
assert_contains "$out_c" "unavailable" "one info line when --list-models fails"
assert_eq "$(printf '%s' "$out_c" | grep -c 'warn cursor' || true)" "0" "no warning when --list-models fails"
rm "$FAKE/cursor-agent"
DPATH="$(stub_path)"
out_c="$(cur_doctor)"
assert_eq "$(printf '%s' "$out_c" | grep -c 'Cursor models' || true)" "0" "no cursor section without a Cursor CLI"

if [ "$FAILS" -gt 0 ]; then
  echo "FAILS=$FAILS" >&2
  exit 1
fi
echo "summary: all ok"
