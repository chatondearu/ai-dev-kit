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
3. During the transition, tooling reads `foam/<kind>/` first and falls back to
   the root `<kind>/`. The lookup is one shared helper,
   `skills/core/cda-foam/scripts/layout.sh`.
4. A project migrates with one command,
   `skills/core/cda-foam/scripts/migrate-layout.sh <repo> [--dry-run]`. It never
   commits. `cda-onboard` reports the old layout with that command, and
   `cda-doc-hygiene` flags a root `prd/` or `plans/` as misplaced.
5. The fallback is removed once every project has migrated (follow-up issue).

## Consequences

- The kit still uses root `prd/` and `plans/` until its own follow-up migration.
  `scripts/verify.sh` sets `DOC_HYGIENE_ALLOW_LEGACY_LAYOUT=1` until then.
- The ADR-016 auto-merge allowlist keeps both layouts: `foam/**` (except
  `foam/features/**`) already covers the new paths.
- A scaffold run on a not-yet-migrated repo creates no `foam/prd/` or
  `foam/plans/`, so that the migration cannot clash with a fresh template.

## Links

- [[ADR-016-foam-first-kanban|ADR-016]]
- [[../product/documentation-layout|documentation-layout]]
