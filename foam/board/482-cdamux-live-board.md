---
title: "feat(cdamux): live Board projection (Fleet tab and GET /v1/board)"
status: ready
priority: P1
updated: 2026-12-06
github_issue: 482
---

## Goal

Read-only live Board: Fleet tab beside Foam, `GET /v1/board`, and `board.card` / `board.scope` on the existing feed. Foam git stays the kanban.

## Acceptance

- [ ] PRD: `prd/PRD-482-cdamux-live-board.md` (approved)
- [ ] Plan: `plans/PLAN-482-cdamux-live-board.md`
- [ ] Snapshot, Fleet tab, and events match ADR-021
- [ ] No foam writes from the tab or the GET handler
