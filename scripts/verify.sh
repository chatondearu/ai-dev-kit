#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

# The worker guard binary (PRD-533): orch.sh and the hook tests run the real one.
(cd cdamux && cargo build -q -p cda-hook)
# A relative CARGO_TARGET_DIR is relative to cdamux/, where cargo ran.
CDA_HOOK="$(cd cdamux && mkdir -p "${CARGO_TARGET_DIR:-target}" && cd "${CARGO_TARGET_DIR:-target}" && pwd -P)/debug/cda-hook"
export CDA_HOOK
(cd cdamux && cargo build -q -p cdamux-cli)
export CDAMUX_BIN="${CDA_HOOK%/cda-hook}/cdamux"

for t in skills/core/cda-dev/scripts/tests/test_*.sh \
  skills/core/cda-dev/scripts/tests/smoke_orch_dry.sh \
  scripts/tests/test_doctor.sh \
  scripts/tests/test_onboard_audit.sh \
  scripts/tests/test_aitools_nix.sh \
  skills/core/cda-kanban/scripts/tests/test_closest_status.sh \
  skills/core/cda-kanban/scripts/tests/test_gh_board.sh \
  skills/core/cda-kanban/scripts/tests/test_foam_board.sh \
  skills/core/cda-kanban/scripts/tests/test_foam_board_reconcile.sh \
  skills/quality/cda-kiss/hooks/test-install.sh \
  cdamux/hooks/test.sh \
  cdamux/hooks/test-wire.sh \
  scripts/tests/test_store_hooks_wire.sh \
  skills/core/cda-doc-hygiene/scripts/tests/test_doc_hygiene.sh \
  skills/core/cda-agents/scripts/tests/test_setup_agents.sh \
  skills/core/cda-prd/scripts/tests/test_new_prd_plan.sh \
  skills/core/cda-foam/scripts/tests/test_import_kanban.sh \
  skills/core/cda-foam/scripts/tests/test_import_board.sh \
  skills/core/cda-foam/scripts/tests/test_migrate_layout.sh; do
  bash "$t"
done
node skills/tools/cda-floorplan/scripts/tests/selfcheck.mjs
node cdamux/web/static/session_tree_selfcheck.mjs
# The kit's own prd/ and plans/ move in a follow-up (ADR-025); drop the variable with it.
DOC_HYGIENE_ALLOW_LEGACY_LAYOUT=1 bash skills/core/cda-doc-hygiene/scripts/doc-hygiene.sh --check
bash skills/quality/cda-kiss/hooks/test.sh
bash skills/design/cda-design-loop/scripts/tests/test_seed_design.sh
bash -n skills/core/cda-kanban/scripts/gh-board.sh
bash -n skills/core/cda-kanban/scripts/foam-board.sh
bash skills/core/cda-kanban/scripts/gh-board.sh reconcile-backlog --help >/dev/null
bash skills/core/cda-kanban/scripts/foam-board.sh --help >/dev/null
(cd cdamux && cargo test)
