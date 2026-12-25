---
title: "feat(cdamux): board reconcile, progress and disk guard in cdamux — .orch/run keeps logs only"
status: done
priority: P2
updated: 2026-12-21
github_issue: 759
blocked_by: [757, 731, 677]
---

## Goal

`cdamux board reconcile` from the `board` projection with one commit; progress from `proj tasks`; disk guard kept. Slice 10 of epic #681 (row 25, risk L).

Plan: [[../archive/plans/PLAN-681-orch-parity-shim|PLAN-681 § Slice 10]] · brief: first comment of the issue

## Acceptance

- [ ] Merged PR, open PR and untouched card give one commit with two status changes; the second run is a no-op.
- [ ] `cdamux merge` calls reconcile once after the lock is released; a failing reconcile never fails the merge.
- [ ] Disk guard refuses below the floor on macOS and Linux fixtures; `bash scripts/verify.sh` green.
