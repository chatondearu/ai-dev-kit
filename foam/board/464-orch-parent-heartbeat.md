---
title: "feat(orch): heartbeat print-mode runs to the parent orchestrator"
status: in-progress
priority: P1
updated: 2026-12-04
github_issue: 464
blocked_by: [463]
---

## Goal

Print-mode `orch.sh` with a parent id sends phase, age, and issue ids on `ORCH_HEARTBEAT_SECS` (default 300).

## Acceptance

- [ ] Reports are at least one interval apart and include phase, age, and issue ids
- [ ] No parent id sends nothing
- [ ] Plan: `plans/PLAN-464-orch-parent-heartbeat.md`
