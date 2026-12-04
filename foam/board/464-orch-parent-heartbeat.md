---
title: "feat(orch): heartbeat print-mode runs to the parent orchestrator"
status: in-review
priority: P1
updated: 2026-12-04
github_issue: 464
blocked_by: [463]
---

## Goal

Print-mode `orch.sh` with a parent id sends phase, age, and issue ids on `ORCH_HEARTBEAT_SECS` (default 300).

## Acceptance

- [x] Reports are at least one interval apart and include phase, age, and issue ids
- [x] No parent id sends nothing
- [x] Plan: `plans/PLAN-464-orch-parent-heartbeat.md`
