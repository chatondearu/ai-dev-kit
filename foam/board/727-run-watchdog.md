---
title: "feat(cdamux): one silent-worker watchdog over tool.call, pane bytes and worktree edits"
status: done
priority: P2
updated: 2026-12-20
github_issue: 727
blocked_by: [722, 725]
---

## Goal

One detector for the run loop and interactive workers; two timers become one. Slice 8 of epic #679.

Plan: [[../archive/plans/PLAN-679-cdamux-run-core|PLAN-679 § Slice 8]] · brief: the issue body

## Acceptance

- [ ] A fully silent stub stops at the threshold: class `silent`, rc 6, next hop skipped.
- [ ] A stub that only edits, only writes pane bytes, or only emits `tool.call` is never stopped; a heavy wait pauses the clock.
- [ ] `stuck.rs` and the loop share one threshold table; `bash scripts/verify.sh` green.
