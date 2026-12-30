---
title: "fix(cdamux): digest shows live workers first and reap handles the finished ones"
status: ready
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

- [ ] With 30 old records, every live worker is still shown within the 1 KB budget
- [ ] Each live worker shows the age of its oldest unread message
- [ ] `reap` handles dormant workers and those whose PRs are all merged; a blocked worker is
      listed with its reason, never killed on its own
- [ ] Item 8 of [[orch-prfix-and-guard-gaps]] passes
- [ ] `bash scripts/verify.sh` green
