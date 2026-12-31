#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

# The worker guard binary (PRD-533): the hook tests run the real one.
(cd cdamux && cargo build -q -p cda-hook)
# A relative CARGO_TARGET_DIR is relative to cdamux/, where cargo ran.
CDA_HOOK="$(cd cdamux && mkdir -p "${CARGO_TARGET_DIR:-target}" && cd "${CARGO_TARGET_DIR:-target}" && pwd -P)/debug/cda-hook"
export CDA_HOOK
(cd cdamux && cargo build -q -p cdamux-cli)
export CDAMUX_BIN="${CDA_HOOK%/cda-hook}/cdamux"

# Syntax of every shell script of the kit.
while IFS= read -r t; do
  bash -n "$t"
done < <(git ls-files 'skills/*.sh')

for t in scripts/tests/test_doctor.sh \
  scripts/tests/test_install_skills.sh \
  scripts/tests/test_onboard_audit.sh \
  scripts/tests/test_aitools_nix.sh \
  skills/core/cda-kanban/scripts/tests/test_closest_status.sh \
  skills/core/cda-kanban/scripts/tests/test_gh_board.sh \
  skills/core/cda-kanban/scripts/tests/test_foam_board.sh \
  skills/quality/cda-kiss/hooks/test-install.sh \
  cdamux/hooks/test.sh \
  cdamux/hooks/test-wire.sh \
  scripts/tests/test_store_hooks_wire.sh \
  skills/core/cda-doc-hygiene/scripts/tests/test_doc_hygiene.sh \
  skills/core/cda-agents/scripts/tests/test_setup_agents.sh \
  skills/core/cda-prd/scripts/tests/test_new_prd_plan.sh \
  skills/core/cda-foam/scripts/tests/test_init.sh \
  skills/core/cda-foam/scripts/tests/test_import_board.sh \
  skills/core/cda-foam/scripts/tests/test_migrate_layout.sh; do
  bash "$t"
done
node skills/tools/cda-floorplan/scripts/tests/selfcheck.mjs
node cdamux/web/static/session_tree_selfcheck.mjs
bash skills/core/cda-doc-hygiene/scripts/doc-hygiene.sh --check
# No broken relative link in foam/, doc/ or docs/: the plan archive moves files (#766).
node scripts/check-links.mjs
# Fenced `cdamux` commands of the operator docs exist (#768).
node scripts/check-doc-commands.mjs
bash scripts/tests/test_check_doc_commands.sh
# Orchestrator skill: body at most 8 KB, references linked, fenced commands exist (#769).
bash scripts/tests/test_check_orch_skill.sh
node scripts/check-doc-commands.mjs skills/core/cda-orchestrator/SKILL.md skills/core/cda-orchestrator/references/*.md
bash skills/quality/cda-kiss/hooks/test.sh
# No contradictory kit text comes back (factory slice 1.12).
bash scripts/tests/test_check_kit_rules.sh
node scripts/check-kit-rules.mjs
# Final layout: no deleted path referenced, no finished plan left (#770).
bash scripts/tests/test_check_final_layout.sh
bash scripts/check-final-layout.sh
# Always-injected budget (#676): assemble enforces CLAUDE.md <= 3072 bytes; AGENTS.md <= 2048.
tmp_claude="$(mktemp)"
bash scripts/assemble-claude-md.sh "$tmp_claude" 2>/dev/null
cmp -s "$tmp_claude" claude/CLAUDE.md || { rm -f "$tmp_claude"; echo "claude/CLAUDE.md is stale: run scripts/assemble-claude-md.sh" >&2; exit 1; }
rm -f "$tmp_claude"
[ "$(wc -c < AGENTS.md)" -le 2048 ] || { echo "AGENTS.md is over 2048 bytes" >&2; exit 1; }
bash skills/design/cda-design-loop/scripts/tests/test_seed_design.sh
bash skills/core/cda-kanban/scripts/gh-board.sh reconcile-backlog --help >/dev/null
bash skills/core/cda-kanban/scripts/foam-board.sh --help >/dev/null
# Runs `cargo test` twice against a sentinel CDAMUX_HOME (#675).
bash scripts/check-hermetic-home.sh
