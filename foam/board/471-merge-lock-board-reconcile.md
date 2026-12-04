---
title: "feat(orch): reconcile the board after a merge-lock merge"
status: in-progress
priority: P1
updated: 2026-12-04
github_issue: 471
---

## Goal

After `merge-lock.sh` merges a pull request, call the same `orch_board_reconcile` that `orch.sh` runs after a successful merge (ADR-016 §3b).

Parent: #459. Not one of the five liveness children. `blocked_by` is clear.

## Acceptance

- [x] A successful `merge` calls `orch_board_reconcile` once, after the merge lock is released
- [x] A refused merge, a lock that is still held, and `merge-lock.sh -- CMD` do not reconcile
- [x] A reconcile failure does not change the merge exit status
- [x] Plan: `plans/PLAN-471-merge-lock-board-reconcile.md`
