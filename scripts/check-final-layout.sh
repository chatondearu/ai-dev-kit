#!/usr/bin/env bash
# Final layout after the removal of the bash harness and the foam diet (#770).
# Usage: check-final-layout.sh [repo]. CDAMUX_BIN: the cdamux that has the archive rule.
set -euo pipefail
ROOT="$(cd "${1:-$(dirname "$0")/..}" && pwd)"
cd "$ROOT"
bad=0
report() { echo "check-final-layout: $*" >&2; bad=1; }

# 1. No reference to a deleted path. foam/ and archive/ are history; the excluded files
# are this check, its test and two test fixtures that only need a path-shaped string.
# The scripts/<name>.sh form is how a skill names its own scripts.
removed='(orch|orch-auto|orch-cleanup|orch-lock-retry|merge-lock|headless)\.sh'
hits="$(git grep -nIE "cda-dev/scripts|cda-graph/scripts|scripts/$removed|import-kanban\.sh|cda-orch-auto\.timer" -- . \
  ':!foam' ':!archive' ':!scripts/check-final-layout.sh' ':!scripts/tests/test_check_final_layout.sh' \
  ':!cdamux/crates/cdamux-core/src/run_review.rs' \
  ':!cdamux/crates/cda-hook/tests/fixtures/guard_cases.jsonl')" || [ $? = 1 ]
[ -z "$hits" ] || report "reference to a deleted path:
$hits"

# 2. The always-read files name cdamux, never a removed script.
hits="$(grep -nE "$removed" AGENTS.md claude/CLAUDE.md)" || [ $? = 1 ]
[ -z "$hits" ] || report "removed script named:
$hits"

# 3. The skills/README.md table lists exactly the skills.
have="$(git ls-files 'skills/*/SKILL.md' | awk -F/ '{print $(NF-1)}' | sort)"
# shellcheck disable=SC2016 # backticks are Markdown, not a substitution
listed="$(grep '^| \*\*' skills/README.md | grep -oE '`[a-z0-9-]+`' | tr -d '`' | sort)"
[ "$have" = "$listed" ] || report "skills/README.md differs from skills/:
$(diff <(echo "$have") <(echo "$listed") || true)"

# 4. No feature catalog.
[ ! -e foam/features ] || report "foam/features/ exists"

# 5. No finished plan in foam/plans/: the rule is the one of `cdamux board reconcile`
# (#766). The stub gh reports no merged PR, so only cards already `done` count, offline.
stub="$(mktemp -d)"; trap 'rm -rf "$stub"' EXIT
cat >"$stub/gh" <<'GH'
#!/bin/sh
case "$1 $2" in
  "repo view") echo '{"nameWithOwner":"o/r","defaultBranchRef":{"name":"main"}}' ;;
  "pr list") echo '[]' ;;
esac
GH
chmod +x "$stub/gh"
out="$(PATH="$stub:$PATH" "${CDAMUX_BIN:-cdamux}" board reconcile --repo "$ROOT")"
hits="$(grep $'^archive\tfoam/plans/' <<<"$out")" || [ $? = 1 ]
[ -z "$hits" ] || report "finished plan not archived (cdamux board reconcile --write):
$hits"

exit "$bad"
