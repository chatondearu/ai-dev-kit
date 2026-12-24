# ADR-025 — foam is the project memory: PRDs and plans live under foam/

#architecture #tooling #foam

- **Status**: accepted
- **Date**: 2026-12-13
- **GitHub**: [#616](https://github.com/chatondearu/ai-dev-kit/issues/616)

## Context

Project memory was split: ADRs, the board and closed plans in `foam/`, PRDs and
active plans in root `prd/` and `plans/`. Links had to cross the two trees, and
every project carried three top-level directories for one thing.

## Decision

1. `foam/` is the project memory. PRDs live in `foam/prd/`, plans in
   `foam/plans/`, closed plans stay in `foam/archive/plans/`. `doc/` is out of
   scope: it mirrors the runtime for operators.
2. New PRDs and plans are written to the new paths. Scaffolds create them.
3. Tooling reads PRDs and plans only from `foam/<kind>/`. The lookup is one
   shared helper, `skills/core/cda-foam/scripts/layout.sh`. A root `<kind>/`
   is not a match.
4. A project migrates with one command,
   `skills/core/cda-foam/scripts/migrate-layout.sh <repo> [--dry-run]`. It never
   commits. `cda-onboard` reports the old layout with that command, and
   `cda-doc-hygiene` flags a root `prd/` or `plans/` as misplaced.
5. The root fallback ended in [#620](https://github.com/chatondearu/ai-dev-kit/issues/620),
   once every project had migrated.

## Consequences

- The kit migrated in [#619](https://github.com/chatondearu/ai-dev-kit/issues/619);
  `scripts/verify.sh` no longer allows the legacy layout.
- Lookups read only `foam/<kind>/` ([#620](https://github.com/chatondearu/ai-dev-kit/issues/620)).
  `DOC_HYGIENE_ALLOW_LEGACY_LAYOUT` is gone. `cda-doc-hygiene` still fails when
  a root `prd/` or `plans/` holds kit documents, and names `migrate-layout.sh`.
- The ADR-016 auto-merge allowlist keeps both layouts: `foam/**` (except
  `foam/features/**`) already covers the new paths.
- A scaffold run on a not-yet-migrated repo creates no `foam/prd/` or
  `foam/plans/`, so that the migration cannot clash with a fresh template.

## Amendment (2026-12-24, #770): foam diet

1. **The card is the contract.** A single-PR task needs only a `foam/board` card
   with `## Goal` and `## Acceptance` (or `## Done when`). A PRD and a plan are
   for multi-PR work or an architecture decision
   ([[ADR-016-foam-first-kanban|ADR-016]]).
2. **Finished plans and PRDs are archived.** `cdamux board reconcile` moves a plan
   whose cards are all `done` to `foam/archive/plans/`, and its PRD to
   `foam/archive/prd/` with the last plan that names it (#766). The rule, and
   the check in `scripts/check-final-layout.sh`, only see plans whose `**GitHub**`
   line (and `## Slices` table, if any) names issues that all have a card. Other
   plans, such as those with only a `**Card**` line, are archived by hand.
3. **No `foam/features/`.** The feature catalog is archived. The auto-merge
   allowlist keeps refusing the path.

## Links

- [[ADR-016-foam-first-kanban|ADR-016]]
- [[../product/documentation-layout|documentation-layout]]
