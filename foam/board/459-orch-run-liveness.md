---
title: "epic(orch): surface stuck runs and stop host-lab fix loops"
status: backlog
priority: P0
updated: 2026-12-03
github_issue: 459
---

Umbrella. Do not dispatch. Children: #460 (push guard), #461 (lab verify),
#462 (lock retry), #463 (silent graph-fix, blocked by #461), #464 (heartbeat,
blocked by #463). Follow-on, not a liveness slice: #471 (merge-lock board
reconcile, ADR-016 §3b, not blocked).

PRD: `prd/PRD-459-orch-run-liveness.md`. ADR-020.
