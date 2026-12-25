# PRD-682 — remove orch.sh, docs sweep, skill triage and foam diet

- **Status**: shipped
- **GitHub**: [#682](https://github.com/chatondearu/ai-dev-kit/issues/682)
- **Date**: 2026-12-19
- **Tags**: #product #kit #cdamux

## Problem

Once `cdamux` does everything and the scripts are shims (epic #681), the bash harness (about 45 test suites and 14 libraries), 104 doc lines, 52 skills of which about 20 nobody references, a 31-line command-heavy `cda-orchestrator` skill and the foam ceremony (`features/`, a plan for every change) are cost without a job: more text injected into every session, more places that go stale. Source: [[../../research/system-audit-2026-12-18|system audit]] §4, §8, §9 slice 10.

## Goals

- [ ] The bash harness and its tests are deleted; cdamux alone reads the `ORCH_*` contract.
- [ ] `doc/` and `docs/` describe `cdamux run|merge|task|log`; no page names a deleted script.
- [ ] About 20 unreferenced skills are archived; `cda-orchestrator` is a body of at most 8 KB plus `references/`.
- [ ] A card with `## Acceptance` is the contract; PRD and plan only for multi-PR work; finished plans and PRDs archive themselves; `foam/features/` is gone.
- [ ] ADR-001 note (orchestration = cdamux), ADR-025 amended, ADR-016/021 final wording.

## Non-goals

- Any new orchestration behaviour (epics #679–#681).
- Deleting history: archives keep files under `archive/` and `foam/archive/`.
- Changing the board statuses or the merge allowlist, except that `foam/features/**` stays a refused path.

## Users & scenarios

| Persona | Scenario |
| ------- | -------- |
| Owner | Opens `doc/orchestration.md` and finds only commands that exist |
| Agent | Loads a 8 KB orchestrator skill and the one reference its event needs |
| Contributor | Files a one-PR fix as a card with Acceptance, no PRD/plan |
| Maintainer | Sees `foam/plans/` contain only live work |

## Requirements

### Functional

- [ ] Start condition for the deletion: one release shipped with the shims (maintainer confirms).
- [ ] The skills kept are exactly those listed in `skills/README.md` and linked by `install.sh`; the archived list has evidence in its PR.
- [ ] Plan archiving is a step of `cdamux board reconcile`, never a deletion, links rewritten.

### Non-functional

- [ ] No coverage is dropped: a deleted bash suite has a Rust or script equivalent, else the worker asks.
- [ ] Docs mirror the code; each page links the `cdamux/docs/*` reference instead of copying tables.
- [ ] Never run `install.sh` on the real config from tests or workers.

## Related project memory

- ADRs: [[../../decisions/ADR-001-host-tools-vs-kit|ADR-001]], [[../../decisions/ADR-016-foam-first-kanban|ADR-016]], [[../../decisions/ADR-021-cdamux-live-board|ADR-021]], [[../../decisions/ADR-025-foam-holds-prd-and-plans|ADR-025]], [[../../decisions/ADR-033-cdamux-run-parity-shim|ADR-033]]
- PRDs: [[PRD-681-orch-parity-shim|PRD-681]]
- Research: [[../../research/system-audit-2026-12-18|system-audit-2026-12-18]]

## Open questions

1. Which skills are archived: planned default is the zero-inbound-reference set, listed with evidence in the PR of #763 for the owner to strike names from.
2. How long "one release" lasts: planned default is the next cdamux release after #760; the maintainer confirms on #767 before it starts.

## Success metrics

- `git grep` for the four script names finds nothing outside the migration note and ADR history.
- Always-loaded skill text shrinks (orchestrator body at most 8 KB, about 20 fewer skills in the listing).
- `foam/plans/` holds no finished plan.

## Implementation pointer

[[../plans/PLAN-682-orch-removal-docs-sweep|PLAN-682]] — slices #763–#770.
