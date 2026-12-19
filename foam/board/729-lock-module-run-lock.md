---
title: "feat(cdamux): run lock and merge lock primitives, cdamux run exits 75 when held"
status: backlog
priority: P2
updated: 2026-12-19
github_issue: 729
blocked_by: [724]
---

## Goal

One lock module on the files `orch.sh` uses; `cdamux run` exits 75 when the run lock is held; `lock` events. Slice 1 of epic #680.

Plan: [[../plans/PLAN-680-cdamux-merge-locks-queue|PLAN-680 § Slice 1]] · brief: the issue body

## Acceptance

- [ ] A second run, or a run against an `orch.sh` holder (and the reverse), exits 75 with the holder's run id.
- [ ] A dead holder is taken over; no child keeps the lock fd open.
- [ ] `bash scripts/verify.sh` green; `lib/lock.sh` not modified.
