---
title: "fix(cdamux): digest shows live workers first and reap handles the finished ones"
status: in-review
priority: P1
updated: 2026-12-31
blocked_by: [factory-1-6-lost-message]
---

## Goal

An orchestrator never respawns a worker that is still alive, nor kills by hand one that is
finished.

Plan: [[../plans/PLAN-factory-throughput|PLAN]] slice 1.7 · tier `medium`. The nameless rows are
item 8 of [[orch-prfix-and-guard-gaps]].

## Acceptance

- [x] With 30 old records, every live worker is still shown within the 1 KB budget
- [x] Each live worker shows the age of its oldest unread message
- [x] `reap` handles dormant workers and those whose PRs are all merged; a blocked worker is
      listed with its reason, never killed on its own
- [x] Item 8 of [[orch-prfix-and-guard-gaps]] passes
- [x] `bash scripts/verify.sh` green
