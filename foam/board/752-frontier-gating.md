---
title: "feat(cdamux): frontier gating — Blocked by parsed at task.create, ready only when blockers are done (cross-repo)"
status: done
priority: P2
updated: 2026-12-20
github_issue: 752
blocked_by: [677, 724, 719]
---

## Goal

`Blocked by:` becomes `task.edge depends`; a task is ready only when its blockers are done. Slice 3 of epic #681 (row 16, risk M).

Plan: [[../archive/plans/PLAN-681-orch-parity-shim|PLAN-681 § Slice 3]] · brief: first comment of the issue

## Acceptance

- [ ] Translated `test_frontier.sh` cases pass (waits, releases, cross-repo, cycle, unreachable repo waits).
- [ ] `cdamux task frontier` equals `lib/frontier.sh` on a shared fixture table.
- [ ] Edges rebuild from the log; `bash scripts/verify.sh` green.
