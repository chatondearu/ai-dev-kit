---
title: "feat(cda-dev): one sprint gate on an integration branch instead of one heavy gate per PR"
status: in-review
priority: P1
updated: 2026-12-14
github_issue: 635
---

## Goal

One `verify-gate` for a batch of PRs, on `integration/<run_id>`, instead of one heavy gate per PR.

## Acceptance

- [x] `orch.sh --gate-batch <PR…>` builds the integration branch, runs `verify-gate`, reports per-PR verdicts; never merges without the existing merge rules (ADR-016 / owner order)
- [x] Conflict between PRs in the batch stops with the pair named
- [x] Tests with stub PRs; docs

## Out of scope

- Replacing the per-issue `verify-gate` inside ready-pickup
- Editing a project's merge-gate script
- Merging PRs from this command
