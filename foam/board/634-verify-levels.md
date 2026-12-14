---
title: "feat(cda-dev): verify levels (slice / pr / gate) so workers never run the merge gate"
status: in-progress
priority: P1
updated: 2026-12-14
github_issue: 634
---

## Goal

Workers run `verify-slice` each iteration. `verify-gate` runs only on the orchestrator merge path.

## Acceptance

- [ ] `orch_resolve_verify` returns the level for the role; `--dry-run` prints `verify[worker]:` / `verify[gate]:`
- [ ] Tests cover each level and the fallback to a single `verify:`
- [ ] `doc/orchestration.md` and the cda-agents AGENTS template document the three lines

## Out of scope

- Editing a project's merge-gate script
- Running `verify-gate` from a worker
