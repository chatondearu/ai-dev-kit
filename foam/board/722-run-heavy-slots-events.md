---
title: "feat(cdamux): heavy verify slots as lock events (ADR-026 slot files kept)"
status: done
priority: P2
updated: 2026-12-20
github_issue: 722
blocked_by: [720]
---

## Goal

Heavy verify steps take a host-wide slot through `cdamux verify`, same slot files, `lock{heavy}` events. Slice 3 of epic #679.

Plan: [[../archive/plans/PLAN-679-cdamux-run-core|PLAN-679 § Slice 3]] · brief: the issue body

## Acceptance

- [ ] `test_heavy_lock.sh` cases pass in Rust.
- [ ] Bash holder and Rust waiter share one slot pool, in both directions.
- [ ] `bash scripts/verify.sh` green; `lib/heavy-lock.sh` not modified.
