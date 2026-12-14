---
title: "feat(cda-dev): verify levels (slice / pr / gate) so workers never run the merge gate"
status: in-review
priority: P1
updated: 2026-12-14
github_issue: 634
---

## Goal

Workers run `verify-slice` each iteration. After review, the orchestrator runs `verify-gate` once when it is declared, including when the branch is up to date and when the ADR-016 merge is skipped. A behind-rebase runs it again.

## Acceptance

- [x] `orch_resolve_verify` returns the level for the role; `--dry-run` prints `verify[worker]:` / `verify[gate]:`
- [x] Tests cover each level and the fallback to a single `verify:`
- [x] `doc/orchestration.md` and the cda-agents AGENTS template document the three lines

## Out of scope

- Editing a project's merge-gate script
- Running `verify-gate` from a worker
