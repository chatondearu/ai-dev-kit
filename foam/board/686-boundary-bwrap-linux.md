---
title: "feat(cdamux): Linux bubblewrap renderer and spawn detection for the boundary plan"
status: backlog
priority: P1
updated: 2026-12-18
github_issue: 686
blocked_by: [685]
---

## Goal

Render the `BoundaryPlan` with bubblewrap and detect user-namespace support at spawn. Needs a Linux host for live acceptance. Slice 2 of epic #674.

Plan: [[../plans/PLAN-674-effect-based-boundary|PLAN-674 § Slice 2]]

## Acceptance

- [ ] bwrap argv per client matches a golden test.
- [ ] On Linux, a write outside the worktree and a network call outside the broker fail for each client.
- [ ] Without user namespaces, spawn exits with an `ask` naming the fix; `bash scripts/verify.sh` green.
