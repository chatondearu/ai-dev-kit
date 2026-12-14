---
title: "feat(cda-dev): verify levels (slice / pr / gate) so workers never run the merge gate"
status: in-review
priority: P1
updated: 2026-12-14
github_issue: 634
---

## Goal

Workers run `verify-slice` each iteration. `verify-gate` runs only on the orchestrator merge path.

## Acceptance

- [x] `orch_resolve_verify` returns the level for the role; `--dry-run` prints `verify[worker]:` / `verify[gate]:`
- [x] Tests cover each level and the fallback to a single `verify:`
- [x] `doc/orchestration.md` and the cda-agents AGENTS template document the three lines

## Out of scope

- Editing a project's merge-gate script
- Running `verify-gate` from a worker
