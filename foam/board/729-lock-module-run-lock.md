---
title: "feat(cdamux): run lock and merge lock primitives, cdamux run exits 75 when held"
status: done
priority: P2
updated: 2026-12-20
github_issue: 729
blocked_by: [673]
---

## Goal

One lock module on the files `orch.sh` uses, with `lock` events. Slice 1 of epic #680. The exit-75 wiring of `cdamux run` moved to #730 (needs #724).

Plan: [[../archive/plans/PLAN-680-cdamux-merge-locks-queue|PLAN-680 § Slice 1]] · brief: the issue body

## Acceptance

- [ ] A Rust holder blocks an `orch.sh` holder and the reverse (lock module test, no `cdamux run` needed); each transition is a `lock` event.
- [ ] A dead holder is taken over; no child keeps the lock fd open.
- [ ] `bash scripts/verify.sh` green; `lib/lock.sh` not modified.
