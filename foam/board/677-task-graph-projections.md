---
title: "feat(cdamux): task graph, projections and digest v2 on the event log"
status: done
priority: P1
updated: 2026-12-20
github_issue: 677
blocked_by: [673]
---

## Goal

`cdamux task ...` writes `task.*` events; `tasks` and `board` projections and `digest` v2 read them.

Plan: [[../archive/plans/PLAN-677-task-graph-projections|PLAN-677]] · PRD: [[../prd/PRD-cdamux-single-source-of-truth|PRD]] · ADR-029

## Acceptance

- [ ] `cdamux task plan <file>` creates tasks and edges as events; `cdamux proj tasks` shows them.
- [ ] `cdamux digest` prints one row per worker with intent, PR + checks, awaiting; `answer` carries `reply_to`.
- [ ] Fleet graph tab renders from the projection after `proj/` is rebuilt from an empty cache.
- [ ] `Blocked by:` becomes a `depends` edge and gates the task; `bash scripts/verify.sh` green.
